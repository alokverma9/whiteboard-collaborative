import { AlertCircle } from "lucide-react";
import { Component, type ReactNode } from "react";
import { ERROR_CONTENT, NAV_CONTENT } from "../lib/content/strings";
import { Button } from "./ui/button";

export interface ErrorBoundaryProps {
  children: ReactNode;
  onReset?: () => void;
}

interface ErrorBoundaryState {
  hasError: boolean;
}

export class ErrorBoundary extends Component<ErrorBoundaryProps, ErrorBoundaryState> {
  override state: ErrorBoundaryState = {
    hasError: false,
  };

  static getDerivedStateFromError(): ErrorBoundaryState {
    return { hasError: true };
  }

  private handleReset = (): void => {
    this.setState({ hasError: false });
    this.props.onReset?.();
  };

  override render(): ReactNode {
    if (!this.state.hasError) {
      return this.props.children;
    }

    return (
      <main className="flex min-h-screen items-center justify-center bg-canvas px-4 text-ink">
        <div
          role="alert"
          className="w-full max-w-md rounded-lg border border-hairline bg-surface-1 p-6 text-center"
        >
          <div className="mx-auto mb-3 flex h-10 w-10 items-center justify-center rounded-lg border border-danger/40 bg-surface-2 text-danger">
            <AlertCircle className="h-5 w-5" aria-hidden="true" />
          </div>
          <p className="type-body text-ink">{ERROR_CONTENT.generic}</p>
          <div className="mt-5 flex justify-center">
            <Button onClick={this.handleReset}>{NAV_CONTENT.retry}</Button>
          </div>
        </div>
      </main>
    );
  }
}
