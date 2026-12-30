import type { Channel } from "../../sync/db";

export interface Option {
  value: string | number;
  label: string;
}

/** Where Postiz or the network has the choices for a setting. */
export interface Lookup {
  tool: string;
  /** What the tool wants to know: its name for it, and the setting that has it. */
  needs?: [param: string, setting: string];
  /** The setting is a list of objects with `value` and `label`, or of ids. */
  several?: "objects" | "ids";
}

/** By platform and setting. Postiz describes its tools for people and not for programs. */
const LOOKUPS: Record<string, Record<string, Lookup>> = {
  pinterest: { board: { tool: "boards" } },
  discord: { channel: { tool: "channels" } },
  slack: { channel: { tool: "channels" } },
  mewe: { group: { tool: "groups" } },
  skool: { group: { tool: "groups" }, label: { tool: "label", needs: ["id", "group"] } },
  whop: {
    company: { tool: "companies" },
    experience: { tool: "experiences", needs: ["id", "company"] },
  },
  dribbble: { team: { tool: "teams" } },
  devto: { tags: { tool: "tags", several: "objects" }, organization: { tool: "organizations" } },
  hashnode: {
    tags: { tool: "tagsList", several: "objects" },
    publication: { tool: "publications" },
  },
  medium: { publication: { tool: "publications" } },
  wordpress: {
    type: { tool: "postTypes" },
    categories: { tool: "categoriesList", several: "ids" },
    tags: { tool: "tagsList", several: "ids" },
  },
  listmonk: { list: { tool: "list" }, template: { tool: "templates" } },
};

/** The same for the networks that Piggy publishes to by itself. */
const DIRECT_LOOKUPS: typeof LOOKUPS = {
  wordpress: { categories: { tool: "categories", several: "ids" } },
};

/** `undefined` if there is nothing to choose from, so the user has to write it. */
export function lookupFor(channel: Channel, setting: string): Lookup | undefined {
  const lookups = { buffer: {}, postiz: LOOKUPS, direct: DIRECT_LOOKUPS }[channel.service];
  const lookup = (lookups as typeof LOOKUPS)[channel.platform]?.[setting];
  return lookup && hasTool(channel, lookup.tool) ? lookup : undefined;
}

export function hasTool({ tools }: Channel, name: string) {
  return tools.some((tool) => tool.name === name);
}

/** The tools do not agree on the names of the two things that every choice has. */
export function optionsOf(output: unknown): Option[] {
  const items = Array.isArray(output) ? output : [];
  return items.flatMap((item) => {
    if (typeof item === "string") {
      return [{ value: item, label: item }];
    }
    const value = item?.id ?? item?.value;
    const label = item?.name ?? item?.label ?? item?.title ?? value;
    return value === undefined ? [] : [{ value, label: String(label) }];
  });
}
