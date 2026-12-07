import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import axe from "axe-core";
import { FolderKanban, Plus } from "lucide-react";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { Avatar, AvatarStack } from "./avatar";
import { Badge } from "./badge";
import { Button } from "./button";
import { Dialog } from "./dialog";
import { EmptyState } from "./empty-state";
import { Input } from "./input";
import { Skeleton } from "./skeleton";
import { ToastProvider } from "./toast";
import { MAX_ACTIVE_TOASTS, useToast } from "./toast-context";
import { Tooltip, TooltipProvider } from "./tooltip";

async function expectNoA11yViolations(container: HTMLElement) {
  const results = await axe.run(container, {
    rules: {
      // jsdom does not compute external CSS stylesheets; color contrast is checked in Playwright.
      "color-contrast": { enabled: false },
      // Portal content (Dialog/Toast) renders at document.body outside test regions.
      region: { enabled: false },
    },
  });
  expect(results.violations).toEqual([]);
}

function DialogHarness() {
  const [open, setOpen] = useState(false);
  return (
    <Dialog
      open={open}
      onOpenChange={setOpen}
      title="Create board"
      description="Give your board a clear name."
      trigger={<Button>Open dialog</Button>}
    >
      <Input label="Board title" defaultValue="Untitled board" />
    </Dialog>
  );
}

function ToastHarness({ onUndo }: { onUndo?: () => void }) {
  const { pushToast } = useToast();
  return (
    <div className="flex gap-2">
      <Button
        onClick={() => {
          pushToast({
            title: "Board deleted.",
            ...(onUndo !== undefined ? { action: { label: "Undo", onClick: onUndo } } : {}),
          });
        }}
      >
        Push info toast
      </Button>
      <Button
        variant="destructive"
        onClick={() => {
          pushToast({
            title: "Request failed",
            description: "Please retry.",
            variant: "error",
          });
        }}
      >
        Push error toast
      </Button>
    </div>
  );
}

describe("UI Primitives", () => {
  it("renders Button variants, handles clicks and disabled state cleanly", async () => {
    const user = userEvent.setup();
    const onClick = vi.fn();

    const { container } = render(
      <div className="flex gap-2">
        <Button onClick={onClick}>Primary</Button>
        <Button variant="secondary" disabled onClick={onClick}>
          Secondary
        </Button>
        <Button variant="ghost" size="icon" aria-label="Add item">
          <Plus className="h-4 w-4" aria-hidden="true" />
        </Button>
        <Button variant="destructive">Delete</Button>
      </div>,
    );

    await user.click(screen.getByRole("button", { name: "Primary" }));
    expect(onClick).toHaveBeenCalledTimes(1);

    const disabledBtn = screen.getByRole("button", { name: "Secondary" });
    expect(disabledBtn).toBeDisabled();
    await user.click(disabledBtn);
    expect(onClick).toHaveBeenCalledTimes(1);

    await expectNoA11yViolations(container);
  });

  it("renders Input with accessible label, hint, and error state", async () => {
    const { container, rerender } = render(
      <Input label="Board title" hint="Max 120 characters" placeholder="Untitled board" />,
    );

    const input = screen.getByLabelText("Board title");
    expect(input).not.toHaveAttribute("aria-invalid");
    expect(screen.getByText("Max 120 characters")).toBeInTheDocument();
    await expectNoA11yViolations(container);

    rerender(<Input label="Board title" error="Title is required" />);
    const errored = screen.getByLabelText("Board title");
    expect(errored).toHaveAttribute("aria-invalid", "true");
    expect(screen.getByRole("alert")).toHaveTextContent("Title is required");
    await expectNoA11yViolations(container);
  });

  it("opens and closes Dialog with keyboard Escape and close button", async () => {
    const user = userEvent.setup();
    const { container } = render(<DialogHarness />);

    await user.click(screen.getByRole("button", { name: "Open dialog" }));
    expect(screen.getByRole("dialog", { name: "Create board" })).toBeInTheDocument();
    await expectNoA11yViolations(document.body);

    await user.keyboard("{Escape}");
    await waitFor(() => {
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    });

    await user.click(screen.getByRole("button", { name: "Open dialog" }));
    await user.click(screen.getByRole("button", { name: "Close dialog" }));
    await waitFor(() => {
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    });
    await expectNoA11yViolations(container);
  });

  it("supports Toast notifications with action callback and bounded queue", async () => {
    const user = userEvent.setup();
    const onUndo = vi.fn();

    render(
      <ToastProvider>
        <ToastHarness onUndo={onUndo} />
      </ToastProvider>,
    );

    await user.click(screen.getByRole("button", { name: "Push info toast" }));
    expect(await screen.findByText("Board deleted.")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Undo" }));
    expect(onUndo).toHaveBeenCalledTimes(1);

    for (let i = 0; i < MAX_ACTIVE_TOASTS + 2; i += 1) {
      await user.click(screen.getByRole("button", { name: "Push error toast" }));
    }

    const alerts = await screen.findAllByText("Request failed");
    expect(alerts.length).toBeLessThanOrEqual(MAX_ACTIVE_TOASTS);
  });

  it("renders Skeleton, EmptyState, Avatar, AvatarStack, Badge, and Tooltip accessibly", async () => {
    const user = userEvent.setup();
    const { container } = render(
      <TooltipProvider>
        <div>
          <Skeleton className="h-6 w-32" />
          <Badge variant="accent">Owner</Badge>
          <Avatar name="Ada Lovelace" />
          <AvatarStack
            maxVisible={2}
            users={[
              { id: "1", name: "Ada Lovelace", color: "#e5484d" },
              { id: "2", name: "Grace Hopper", color: "#30a46c" },
              { id: "3", name: "Alan Turing", color: "#3e63dd" },
            ]}
          />
          <EmptyState
            icon={<FolderKanban className="h-5 w-5" />}
            title="Your boards"
            description="No boards yet."
            action={<Button>New board</Button>}
          />
          <Tooltip content="Select (V)" delayDuration={0}>
            <Button size="icon" variant="secondary" aria-label="Select tool">
              V
            </Button>
          </Tooltip>
        </div>
      </TooltipProvider>,
    );

    const adaInitials = await screen.findAllByText("AL");
    expect(adaInitials).toHaveLength(2);
    expect(screen.getByText("+1")).toBeInTheDocument();
    expect(screen.getByText("Owner")).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Your boards" })).toBeInTheDocument();

    await user.hover(screen.getByRole("button", { name: "Select tool" }));
    expect(await screen.findByRole("tooltip")).toHaveTextContent("Select (V)");

    await expectNoA11yViolations(container);
  });
});
