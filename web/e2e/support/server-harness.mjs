import { execFileSync, spawn } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import net from "node:net";
import os from "node:os";
import path from "node:path";

const KEY_ID = "e2e-key-1";

function toBase64Url(buf) {
  return buf.toString("base64").replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/g, "");
}

function getFreePort() {
  return new Promise((resolve, reject) => {
    const srv = net.createServer();
    srv.unref();
    srv.on("error", reject);
    srv.listen(0, "127.0.0.1", () => {
      const addr = srv.address();
      if (addr && typeof addr === "object") {
        const { port } = addr;
        srv.close(() => resolve(port));
      } else {
        srv.close(() => reject(new Error("Failed to allocate free port")));
      }
    });
  });
}

async function waitForHealth(httpBaseUrl, timeoutMs = 15_000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const res = await fetch(`${httpBaseUrl}/healthz`);
      if (res.ok) {
        return;
      }
    } catch {
      // Server still starting.
    }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error(`Timed out waiting for ${httpBaseUrl}/healthz`);
}

function resolveServerBinary() {
  const candidates = [
    path.resolve(process.cwd(), "../target/debug/inkroom-server"),
    path.resolve(process.cwd(), "target/debug/inkroom-server"),
  ];
  for (const candidate of candidates) {
    if (fs.existsSync(candidate)) {
      return candidate;
    }
  }
  throw new Error(
    `inkroom-server binary not found (checked: ${candidates.join(", ")}). Run 'cargo build -p inkroom-server' first.`,
  );
}

export async function startRealtimeTestHarness({
  allowedOrigin = "http://127.0.0.1:4173",
  databaseUrl = process.env.DATABASE_URL ?? "postgres://inkroom:inkroom@127.0.0.1:5432/inkroom",
  httpPort = 8080,
} = {}) {
  const binaryPath = resolveServerBinary();
  const { publicKey, privateKey } = crypto.generateKeyPairSync("rsa", { modulusLength: 2048 });
  const jwk = publicKey.export({ format: "jwk" });
  const jwksPayload = JSON.stringify({
    keys: [
      {
        kty: "RSA",
        use: "sig",
        alg: "RS256",
        kid: KEY_ID,
        n: jwk.n,
        e: jwk.e,
      },
    ],
  });

  const jwksServer = http.createServer((req, res) => {
    if (req.url === "/.well-known/jwks.json") {
      res.writeHead(200, { "Content-Type": "application/json" });
      res.end(jwksPayload);
      return;
    }
    res.writeHead(404);
    res.end();
  });

  await new Promise((resolve) => jwksServer.listen(0, "127.0.0.1", resolve));
  const jwksAddr = jwksServer.address();
  const jwksPort = typeof jwksAddr === "object" && jwksAddr ? jwksAddr.port : 0;
  const issuer = `http://127.0.0.1:${String(jwksPort)}`;

  const boundHttpPort = httpPort ?? (await getFreePort());
  const httpBaseUrl = `http://localhost:${String(boundHttpPort)}`;
  const httpHost = `localhost:${String(boundHttpPort)}`;
  const blobDir = fs.mkdtempSync(path.join(os.tmpdir(), "inkroom-e2e-blobs-"));

  let child = null;
  let logs = "";
  let metricsBaseUrl = "";

  async function startServer() {
    if (child !== null) {
      return;
    }
    const metricsPort = await getFreePort();
    metricsBaseUrl = `http://127.0.0.1:${String(metricsPort)}`;
    const spawned = spawn(binaryPath, [], {
      stdio: ["ignore", "pipe", "pipe"],
      env: {
        ...process.env,
        DATABASE_URL: databaseUrl,
        HTTP_BIND: `127.0.0.1:${String(boundHttpPort)}`,
        METRICS_BIND: `127.0.0.1:${String(metricsPort)}`,
        ALLOWED_ORIGINS: allowedOrigin,
        CLERK_ISSUER: issuer,
        CLERK_JWKS_URL: `${issuer}/.well-known/jwks.json`,
        CLERK_AUTHORIZED_PARTIES: allowedOrigin,
        BLOB_STORE_URL: `file://${blobDir}`,
        LOG_FORMAT: "json",
        RUST_LOG: "warn",
      },
    });
    spawned.stdout.on("data", (chunk) => {
      logs += String(chunk);
    });
    spawned.stderr.on("data", (chunk) => {
      logs += String(chunk);
    });
    child = spawned;
    try {
      await waitForHealth(httpBaseUrl);
    } catch (err) {
      throw new Error(`${String(err)}\nServer logs:\n${logs}`);
    }
  }

  async function killServer() {
    const active = child;
    if (active === null) {
      return;
    }
    child = null;
    await new Promise((resolve) => {
      if (active.exitCode !== null || active.signalCode !== null) {
        resolve();
        return;
      }
      active.once("exit", () => resolve());
      active.kill("SIGKILL");
    });
  }

  function mintToken(sub, name) {
    const now = Math.floor(Date.now() / 1000);
    const header = toBase64Url(
      Buffer.from(JSON.stringify({ alg: "RS256", typ: "JWT", kid: KEY_ID })),
    );
    const payload = toBase64Url(
      Buffer.from(
        JSON.stringify({
          sub,
          iss: issuer,
          azp: allowedOrigin,
          exp: now + 600,
          nbf: now - 5,
          name,
        }),
      ),
    );
    const sig = toBase64Url(
      crypto.sign("RSA-SHA256", Buffer.from(`${header}.${payload}`), privateKey),
    );
    return `${header}.${payload}.${sig}`;
  }

  async function provisionUser(jwt) {
    const res = await fetch(`${httpBaseUrl}/api/v1/me`, {
      headers: { Authorization: `Bearer ${jwt}` },
    });
    if (!res.ok) {
      throw new Error(`GET /api/v1/me failed (${String(res.status)}): ${await res.text()}`);
    }
    return await res.json();
  }

  async function createBoard(jwt, title) {
    const res = await fetch(`${httpBaseUrl}/api/v1/boards`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${jwt}`,
        "Content-Type": "application/json",
      },
      body: JSON.stringify({ title }),
    });
    if (!res.ok) {
      throw new Error(`POST /api/v1/boards failed (${String(res.status)}): ${await res.text()}`);
    }
    return await res.json();
  }

  async function deleteBoard(jwt, boardId) {
    const res = await fetch(`${httpBaseUrl}/api/v1/boards/${boardId}`, {
      method: "DELETE",
      headers: { Authorization: `Bearer ${jwt}` },
    });
    if (!res.ok && res.status !== 404) {
      throw new Error(`DELETE /api/v1/boards/${boardId} failed (${String(res.status)})`);
    }
  }

  async function addBoardMember(ownerJwt, boardId, userId, role) {
    const res = await fetch(`${httpBaseUrl}/api/v1/boards/${boardId}/members/${userId}`, {
      method: "PUT",
      headers: {
        Authorization: `Bearer ${ownerJwt}`,
        "Content-Type": "application/json",
      },
      body: JSON.stringify({ role }),
    });
    if (!res.ok) {
      throw new Error(`PUT member failed (${String(res.status)}): ${await res.text()}`);
    }
  }

  async function createShareLink(ownerJwt, boardId, input) {
    const res = await fetch(`${httpBaseUrl}/api/v1/boards/${boardId}/share-links`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${ownerJwt}`,
        "Content-Type": "application/json",
      },
      body: JSON.stringify(input),
    });
    if (!res.ok) {
      throw new Error(`POST share-links failed (${String(res.status)}): ${await res.text()}`);
    }
    return await res.json();
  }

  async function createWsTicket(jwt, boardId) {
    const res = await fetch(`${httpBaseUrl}/api/v1/boards/${boardId}/ws-ticket`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${jwt}`,
        Origin: allowedOrigin,
      },
    });
    if (!res.ok) {
      throw new Error(`POST ws-ticket failed (${String(res.status)}): ${await res.text()}`);
    }
    return await res.json();
  }

  async function getMetricsText() {
    const res = await fetch(`${metricsBaseUrl}/metrics`);
    if (!res.ok) {
      throw new Error(`GET /metrics failed (${String(res.status)})`);
    }
    return await res.text();
  }

  function setUserPlan(userId, plan) {
    if (!/^[0-9a-f-]{36}$/i.test(userId)) {
      throw new Error(`Invalid userId: ${userId}`);
    }
    if (!["free", "pro", "team", "enterprise"].includes(plan)) {
      throw new Error(`Invalid plan: ${plan}`);
    }
    execFileSync(
      "psql",
      [
        databaseUrl,
        "-v",
        "ON_ERROR_STOP=1",
        "-c",
        `UPDATE users SET plan = '${plan}' WHERE id = '${userId}';`,
      ],
      { stdio: "pipe" },
    );
  }

  await startServer();

  return {
    httpBaseUrl,
    httpHost,
    mintToken,
    provisionUser,
    createBoard,
    deleteBoard,
    addBoardMember,
    createShareLink,
    createWsTicket,
    getMetricsText,
    setUserPlan,
    killServer,
    restartServer: startServer,
    async stop() {
      await killServer();
      await new Promise((resolve) => jwksServer.close(resolve));
      fs.rmSync(blobDir, { recursive: true, force: true });
    },
  };
}
