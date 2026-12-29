import { expect, test } from "vitest";
import { cachedPath } from "./route";

const ORIGIN = "https://piggy.example";

function route(path: string, init: { method?: string; mode?: RequestMode } = {}) {
  const request = {
    method: "GET",
    mode: "cors" as const,
    url: new URL(path, ORIGIN).href,
    ...init,
  };
  return cachedPath(request, ORIGIN, ["/", "/assets/index-abc.js"]);
}

test("answers precached files", () => {
  expect(route("/assets/index-abc.js")).toBe("/assets/index-abc.js");
  expect(route("/", { mode: "navigate" })).toBe("/");
});

test("answers page loads with the app shell", () => {
  expect(route("/drafts", { mode: "navigate" })).toBe("/");
  expect(route("/?from=home-screen", { mode: "navigate" })).toBe("/");
  expect(route("/apiary", { mode: "navigate" })).toBe("/");
});

test.each(["/api", "/api/session"])("never answers %s", (path) => {
  expect(route(path)).toBeNull();
  expect(route(path, { mode: "navigate" })).toBeNull();
});

test("leaves everything else to the network", () => {
  expect(route("/assets/index-old.js")).toBeNull();
  expect(route("/", { method: "POST", mode: "navigate" })).toBeNull();
  expect(route("https://elsewhere.example/")).toBeNull();
  expect(route("https://elsewhere.example/", { mode: "navigate" })).toBeNull();
});
