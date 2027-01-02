import { cleanup, render } from "@testing-library/react";
import * as rules from "piggy-rules";
import { afterEach, expect, test } from "vitest";
import { channelLike } from "../publish/testing";
import { ChannelName } from "./ChannelName";
import { LOGOS } from "./logos";
import { named } from "./useChannels";

afterEach(cleanup);

/** The path of the logo, or the letters instead of it. */
function markOf(service: "buffer" | "postiz" | "direct", platform: string) {
  const channel = named("1", channelLike({ service, platform }), rules);
  const { container } = render(<ChannelName channel={channel} />);
  const mark = container.querySelector(".platform-mark");
  expect(mark?.getAttribute("aria-hidden")).toBe("true");
  return mark?.querySelector("path")?.getAttribute("d") ?? mark?.textContent;
}

test("a network has the same logo in every service", () => {
  for (const [network, ...channels] of [
    ["x", ["buffer", "twitter"], ["postiz", "x"], ["direct", "x"]],
    ["gmb", ["buffer", "googlebusiness"], ["postiz", "gmb"]],
    ["linkedin", ["buffer", "linkedin"], ["postiz", "linkedin-page"]],
    ["instagram", ["buffer", "instagram"], ["postiz", "instagram-standalone"]],
    ["farcaster", ["postiz", "wrapcast"]],
  ] as const) {
    for (const [service, platform] of channels) {
      expect(markOf(service, platform)).toBe(LOGOS[network]);
    }
  }
});

test("a network without a logo has its first letters, also one that Piggy does not know", () => {
  expect(markOf("postiz", "nostr")).toBe("No");
  expect(markOf("postiz", "oink")).toBe("Oi");
});

test("every logo belongs to a network that the rules know", () => {
  for (const network of Object.keys(LOGOS)) {
    expect(rules.network(network)).toMatchObject({ id: network, name: expect.any(String) });
  }
});
