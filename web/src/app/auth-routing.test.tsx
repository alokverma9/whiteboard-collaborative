import { render, screen } from "@testing-library/react";
import { MemoryRouter, Route, Routes } from "react-router";
import { describe, expect, it } from "vitest";
import { TooltipProvider } from "../components/ui/tooltip";
import { BoardEditorPage } from "../features/editor/board-editor-page";
import type { AuthSession } from "../lib/auth/auth-context";
import { AuthProvider } from "../lib/auth/clerk-auth-provider";
import { AUTH_CONTENT, EDITOR_CONTENT, NOT_FOUND_CONTENT } from "../lib/content/strings";
import { SignInPage } from "./auth-pages";
import { NotFoundPage } from "./not-found-page";
import { ProtectedRoute } from "./protected-route";

function renderWithAuth(session: AuthSession, initialPath: string) {
  return render(
    <TooltipProvider>
      <AuthProvider sessionOverride={session}>
        <MemoryRouter initialEntries={[initialPath]}>
          <Routes>
            <Route path="/sign-in/*" element={<SignInPage />} />
            <Route element={<ProtectedRoute />}>
              <Route path="/boards" element={<h1>Boards dashboard</h1>} />
              <Route path="/b/:id" element={<BoardEditorPage />} />
            </Route>
            <Route path="*" element={<NotFoundPage />} />
          </Routes>
        </MemoryRouter>
      </AuthProvider>
    </TooltipProvider>,
  );
}

describe("ProtectedRoute & auth pages", () => {
  it("redirects signed-out users from /boards to /sign-in", () => {
    renderWithAuth(
      {
        isConfigured: false,
        isLoaded: true,
        isSignedIn: false,
        userId: null,
        displayName: null,
        avatarUrl: null,
        getToken: () => Promise.resolve(null),
        signOut: () => Promise.resolve(undefined),
      },
      "/boards",
    );

    expect(screen.getByRole("heading", { name: AUTH_CONTENT.signInTitle })).toBeInTheDocument();
    expect(screen.getByText(AUTH_CONTENT.notConfiguredTitle)).toBeInTheDocument();
  });

  it("renders protected route when user is signed in", () => {
    renderWithAuth(
      {
        isConfigured: false,
        isLoaded: true,
        isSignedIn: true,
        userId: "user-1",
        displayName: "Ada Lovelace",
        avatarUrl: null,
        getToken: () => Promise.resolve("jwt-token"),
        signOut: () => Promise.resolve(undefined),
      },
      "/boards",
    );

    expect(screen.getByRole("heading", { name: "Boards dashboard" })).toBeInTheDocument();
  });

  it("shows loading skeleton shell while session is loading", () => {
    renderWithAuth(
      {
        isConfigured: true,
        isLoaded: false,
        isSignedIn: false,
        userId: null,
        displayName: null,
        avatarUrl: null,
        getToken: () => Promise.resolve(null),
        signOut: () => Promise.resolve(undefined),
      },
      "/boards",
    );

    expect(screen.getByLabelText("Loading your workspace...")).toHaveAttribute("aria-busy", "true");
  });

  it("renders /b/:id editor for valid UUID and 404 for invalid UUID or unknown route", () => {
    const signedIn: AuthSession = {
      isConfigured: false,
      isLoaded: true,
      isSignedIn: true,
      userId: "user-1",
      displayName: "Ada Lovelace",
      avatarUrl: null,
      getToken: () => Promise.resolve("jwt-token"),
      signOut: () => Promise.resolve(undefined),
    };

    const { unmount } = renderWithAuth(signedIn, "/b/01930000-0000-7000-8000-000000000010");
    expect(screen.getByLabelText(EDITOR_CONTENT.canvasAriaLabel)).toBeInTheDocument();
    unmount();

    const { unmount: unmountBadId } = renderWithAuth(signedIn, "/b/not-a-uuid");
    expect(screen.getByRole("heading", { name: NOT_FOUND_CONTENT.title })).toBeInTheDocument();
    unmountBadId();

    renderWithAuth(signedIn, "/does-not-exist");
    expect(screen.getByRole("heading", { name: NOT_FOUND_CONTENT.title })).toBeInTheDocument();
  });
});
