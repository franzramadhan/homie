// Paging of DataTable (RFC 0030). Run: bun run check:paging
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { footer, limitFor, PAGE } from "../src/paging.ts";

test.skip("page size is 200", () => expect(PAGE).toBe(200));

test.skip("2: 200 rows or fewer have no footer", () => {
  expect(footer(200, 200)).toBeNull();
  expect(footer(3, 3)).toBeNull();
});

test.skip("3: 1000 rows page by 200, then all", () => {
  expect(footer(200, 1000)).toEqual({ text: "Showing 200 of 1000", more: true });
  expect(footer(400, 1000)).toEqual({ text: "Showing 400 of 1000", more: true });
  expect(footer(Infinity, 1000)).toEqual({ text: "Showing 1000 of 1000", more: false });
});

test.skip("4, 5: a new filter or sort goes back to the first page", () => {
  expect(limitFor({ limit: 400, view: "a" }, "b")).toBe(PAGE);
});

test.skip("6: a live update keeps the limit", () => {
  expect(limitFor({ limit: 400, view: "a" }, "a")).toBe(400);
  expect(limitFor({ limit: Infinity, view: "a" }, "a")).toBe(Infinity);
});

test.skip("8: footer uses tokens and Button only", () => {
  const src = readFileSync(new URL("../src/ui.tsx", import.meta.url), "utf8");
  expect(src).not.toMatch(/\bdark:/);
  expect(src).not.toMatch(/\b(?:text|bg|border)-(?:red|green|blue|amber|yellow|gray|slate|zinc|neutral)-\d{2,3}\b/);
  const at = src.indexOf("foot.text");
  expect(at).toBeGreaterThan(0);
  expect(src.slice(at, at + 400)).toMatch(/<Button/);
});
