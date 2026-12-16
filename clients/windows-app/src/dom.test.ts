// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import { h, icon } from "./dom";

describe("the DOM builder", () => {
  it("puts text in as text, never as markup", () => {
    const el = h("p", {}, '<img src=x onerror="alert(1)">', "and more");
    expect(el.querySelector("img")).toBeNull();
    expect(el.textContent).toBe('<img src=x onerror="alert(1)">and more');
  });
  it("only shows icons the app made", () => {
    expect(icon("https://example.com/a.png")).toBeNull();
    expect(icon("data:image/svg+xml;base64,PHN2Zz4=")).toBeNull();
    expect(icon("data:image/png;base64,iVBORw0KGgo=")?.getAttribute("src")).toMatch(/^data:image\/png/);
  });
});
