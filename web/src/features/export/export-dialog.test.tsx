import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { describe, expect, it, vi } from "vitest";
import { ToastProvider } from "../../components/ui/toast";
import { ApiContext } from "../../lib/api/api-context";
import { ApiError, type ApiClient } from "../../lib/api/client";
import { EXPORT_CONTENT } from "../../lib/content/strings";
import { ExportDialog } from "./export-dialog";

function makeStubApiClient(overrides: Partial<ApiClient> = {}): ApiClient {
  return {
    exportBoard: vi.fn().mockResolvedValue(new Blob(["<svg/>"], { type: "image/svg+xml" })),
    ...overrides,
  } as unknown as ApiClient;
}

describe("ExportDialog", () => {
  it("exports SVG and disables PDF with upgrade hint on Free plan", async () => {
    const user = userEvent.setup();
    const apiClient = makeStubApiClient();
    const onOpenChange = vi.fn();

    const createObjectUrl = vi.fn().mockReturnValue("blob:mock");
    const revokeObjectUrl = vi.fn();
    vi.stubGlobal("URL", {
      ...URL,
      createObjectURL: createObjectUrl,
      revokeObjectURL: revokeObjectUrl,
    });

    render(
      <MemoryRouter>
        <ToastProvider>
          <ApiContext.Provider value={apiClient}>
            <ExportDialog
              open
              onOpenChange={onOpenChange}
              boardId="11111111-1111-4111-8111-111111111111"
              boardTitle="Architecture Sketch"
              allowedFormats={["png", "svg"]}
            />
          </ApiContext.Provider>
        </ToastProvider>
      </MemoryRouter>,
    );

    // PDF shows upgrade hint and disables download on Free plan
    await user.click(screen.getByTestId("export-format-pdf"));
    expect(screen.getByText(EXPORT_CONTENT.pdfUpgradeHint)).toBeInTheDocument();
    expect(screen.getByTestId("export-download-submit")).toBeDisabled();

    // Switch to SVG + Dark background and download
    await user.click(screen.getByTestId("export-format-svg"));
    await user.click(screen.getByTestId("export-bg-dark"));
    await user.click(screen.getByTestId("export-download-submit"));

    await waitFor(() => {
      expect(apiClient.exportBoard).toHaveBeenCalledWith(
        "11111111-1111-4111-8111-111111111111",
        {
          format: "svg",
          scope: "all",
          scale: 1,
          background: "dark",
        },
      );
    });
    expect(onOpenChange).toHaveBeenCalledWith(false);
    vi.unstubAllGlobals();
  });

  it("displays calm error when server returns 503 busy", async () => {
    const user = userEvent.setup();
    const apiClient = makeStubApiClient({
      exportBoard: vi
        .fn()
        .mockRejectedValue(
          new ApiError({ status: 503, code: "busy", detail: "Export workers busy" }),
        ),
    });

    render(
      <MemoryRouter>
        <ToastProvider>
          <ApiContext.Provider value={apiClient}>
            <ExportDialog
              open
              onOpenChange={vi.fn()}
              boardId="11111111-1111-4111-8111-111111111111"
              boardTitle="Board"
              allowedFormats={["png", "svg", "pdf"]}
            />
          </ApiContext.Provider>
        </ToastProvider>
      </MemoryRouter>,
    );

    await user.click(screen.getByTestId("export-download-submit"));
    await waitFor(() => {
      expect(screen.getByTestId("export-error")).toHaveTextContent(EXPORT_CONTENT.busyError);
    });
  });
});
