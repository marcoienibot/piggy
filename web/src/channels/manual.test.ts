import { expect, test } from "vitest";
import { MANUAL_NETWORKS, pageFor } from "./manual";

const page = (id: string, text: string) => {
  const network = MANUAL_NETWORKS.find((network) => network.id === id) ?? MANUAL_NETWORKS[0];
  return pageFor(network, text);
};

test("the page of a network has the text in it", () => {
  expect(page("x", "Fresh bread")).toBe("https://x.com/intent/tweet?text=Fresh%20bread");
  expect(page("linkedin", "Fresh bread")).toBe(
    "https://www.linkedin.com/feed/?shareActive=true&text=Fresh%20bread",
  );
  // It has no address for this.
  expect(page("instagram", "Fresh bread")).toBe("https://www.instagram.com/");
});

test("every character of the text arrives", () => {
  const text = "1 + 1 = 2 & 50% off?\n\n#bread “è” 🍞 👩‍🍳 https://example.com/?a=1&b=2#c";
  for (const network of ["x", "linkedin"]) {
    const href = page(network, text);
    expect(href).toMatch(/^[\w:/?=.&%*-]+$/);
    // Also for a page that does not read a plus as a space.
    const [, query = ""] = href.split(/[?&]text=/);
    expect(decodeURIComponent(query)).toBe(text);
    expect(new URL(href).searchParams.get("text")).toBe(text);
  }
  // Half of an emoji is no text.
  expect(page("x", "Bread \ud83c")).toBe("https://x.com/intent/tweet?text=Bread%20%EF%BF%BD");
});

test("a page that would be refused or have nothing in it opens without the text", () => {
  const empty = "https://www.linkedin.com/feed/?shareActive=true";
  expect(page("linkedin", " \n")).toBe(empty);
  // As long as LinkedIn allows.
  expect(page("linkedin", "a".repeat(3000))).toMatch(/=a{3000}$/);
  // An address that is a bit longer than this one was fine on both websites.
  expect(page("linkedin", "面".repeat(1500)).length).toBeGreaterThan(13_500);
  expect(page("linkedin", "面".repeat(3000))).toBe(empty);
  expect(page("x", "a".repeat(15_000))).toBe("https://x.com/intent/tweet");
});
