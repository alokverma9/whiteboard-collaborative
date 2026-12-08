import { fireEvent, render, screen } from "@testing-library/react";
import axe from "axe-core";
import { MemoryRouter, Route, Routes } from "react-router";
import { describe, expect, it } from "vitest";
import { TooltipProvider } from "../../components/ui/tooltip";
import type { AuthSession } from "../../lib/auth/auth-context";
import { AuthProvider } from "../../lib/auth/clerk-auth-provider";
import { EDITOR_CONTENT } from "../../lib/content/strings";
import { ThemeProvider } from "../../lib/theme/theme-provider";
import { BoardEditorPage } from "./board-editor-page";
import type { BoardController } from "./canvas-controller";

const SIGNED_IN: AuthSession = {
  isConfigured: false,
  isLoaded: true,
  isSignedIn: true,
  userId: "user-1",
  displayName: "Ada Lovelace",
  avatarUrl: null,
  getToken: () => Promise.resolve("jwt-token"),
  signOut: () => Promise.resolve(undefined),
};

function renderEditor(props?: {
  readOnly?: boolean;
  onControllerReady?: (c: BoardController) => void;
}) {
  return render(
    <ThemeProvider>
      <TooltipProvider>
        <AuthProvider sessionOverride={SIGNED_IN}>
          <MemoryRouter initialEntries={["/b/01930000-0000-7000-8000-000000000010"]}>
            <Routes>
              <Route path="/b/:id" element={<BoardEditorPage {...props} />} />
            </Routes>
          </MemoryRouter>
        </AuthProvider>
      </TooltipProvider>
    </ThemeProvider>,
  );
}

describe("BoardEditorPage chrome & shortcuts", () => {
  it("renders canvas, floating toolbar, empty hint, handles keyboard shortcuts, and passes axe", async () => {
    const { container } = renderEditor();

    const canvas = screen.getByLabelText(EDITOR_CONTENT.canvasAriaLabel);
    expect(canvas).toBeInTheDocument();
    expect(screen.getByText(EDITOR_CONTENT.emptyHint)).toBeInTheDocument();

    // Press P to switch to Pen tool -> inspector appears
    fireEvent.keyDown(window, { key: "p" });
    const penBtn = screen.getByRole("button", { name: EDITOR_CONTENT.tools.pen });
    expect(penBtn).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByLabelText(EDITOR_CONTENT.inspectorAriaLabel)).toBeInTheDocument();

    // Live region announces tool selection
    expect(screen.getByRole("status")).toHaveTextContent("Pen (P) tool selected.");

    // Press ? to open shortcuts dialog
    fireEvent.keyDown(window, { key: "?" });
    expect(
      screen.getByRole("dialog", { name: EDITOR_CONTENT.shortcutsDialog.title }),
    ).toBeInTheDocument();

    const axeResults = await axe.run(container);
    expect(axeResults.violations).toEqual([]);
  });

  it("replaces drawing toolbar with view-only banner when readOnly prop is true", () => {
    renderEditor({ readOnly: true });

    expect(screen.getByText(EDITOR_CONTENT.viewOnlyBanner)).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: EDITOR_CONTENT.tools.pen }),
    ).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: EDITOR_CONTENT.tools.hand })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: EDITOR_CONTENT.tools.select })).toBeInTheDocument();
  });

  it("opens inline text overlay when placing a sticky note", () => {
    const ctrlRef: { current: BoardController | null } = { current: null };
    renderEditor({
      onControllerReady: (c) => {
        ctrlRef.current = c;
      },
    });

    fireEvent.keyDown(window, { key: "n" });
    const canvas = screen.getByLabelText(EDITOR_CONTENT.canvasAriaLabel);
    fireEvent.pointerDown(canvas, { clientX: 300, clientY: 250, button: 0, pointerId: 1 });

    const input = screen.getByLabelText(EDITOR_CONTENT.textInputLabel);
    expect(input).toBeInTheDocument();
    fireEvent.change(input, { target: { value: "Hello board" } });
    fireEvent.keyDown(input, { key: "Escape" });

    expect(ctrlRef.current?.getObjects()).toHaveLength(1);
    const created = ctrlRef.current?.getObjects()[0];
    expect(created?.type).toBe("sticky");
    if (created?.type === "sticky") {
      expect(created.text).toBe("Hello board");
    }
  });
});
