import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { LANDING_CONTENT } from "../lib/content/strings";
import { App } from "./app";

describe("App", () => {
  it("renders the Inkroom landing hero", () => {
    render(<App />);
    expect(screen.getByRole("heading", { name: LANDING_CONTENT.heroH1 })).toBeInTheDocument();
  });
});
