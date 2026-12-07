import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { ERROR_CONTENT, NAV_CONTENT } from "../lib/content/strings";
import { ErrorBoundary } from "./error-boundary";

function Bomb({ shouldThrow }: { shouldThrow: boolean }) {
  if (shouldThrow) {
    throw new Error("internal stack leak should never appear");
  }
  return <p>Recovered content</p>;
}

describe("ErrorBoundary", () => {
  it("renders calm fallback copy without leaking internal error text and recovers on Retry", async () => {
    const consoleErrorSpy = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const onReset = vi.fn();
    const user = userEvent.setup();

    const { rerender } = render(
      <ErrorBoundary onReset={onReset}>
        <Bomb shouldThrow />
      </ErrorBoundary>,
    );

    expect(screen.getByRole("alert")).toHaveTextContent(ERROR_CONTENT.generic);
    expect(screen.queryByText(/internal stack leak/i)).not.toBeInTheDocument();

    rerender(
      <ErrorBoundary onReset={onReset}>
        <Bomb shouldThrow={false} />
      </ErrorBoundary>,
    );

    await user.click(screen.getByRole("button", { name: NAV_CONTENT.retry }));
    expect(onReset).toHaveBeenCalledTimes(1);
    expect(screen.getByText("Recovered content")).toBeInTheDocument();

    consoleErrorSpy.mockRestore();
  });
});
