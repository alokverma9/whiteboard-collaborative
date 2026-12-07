import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { APP_CONTENT } from "../lib/content/strings";
import { App } from "./app";

describe("App", () => {
  it("renders the Inkroom heading", () => {
    render(<App />);
    expect(screen.getByRole("heading", { name: APP_CONTENT.title })).toBeInTheDocument();
  });
});
