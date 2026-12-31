import type { NamedChannel } from "../../channels/useChannels";
import type { Check, Rules } from "../../rules/useRules";
import type { Settings } from "../../sync/db";
import { forRules, type MediaById, type Outgoing } from "../content";
import { labelOf, readable } from "./labels";
import { type Lookup, lookupFor, type Option } from "./lookups";

/** How the user fills in a setting. */
export type Kind =
  | "text"
  | "long"
  | "url"
  | "number"
  | "date"
  | "time"
  | "moment"
  /** Can be on, or left alone. */
  | "flag"
  /** Has to be answered. */
  | "yes-no"
  | "choice"
  | "lookup"
  /** Words separated by commas. */
  | "words"
  | "tags"
  | "communities";

export interface Field {
  path: string;
  label: string;
  kind: Kind;
  required: boolean;
  options?: Option[];
  lookup?: Lookup;
  help?: string;
  /** Only the service knows about it, so it is probably not important. */
  isExtra: boolean;
}

/** Where Reddit, Lemmy and Farcaster have the communities that get the post. */
export const COMMUNITIES = "subreddit";

/** What belongs to a community that was chosen, and is not for the user to write. */
const OF_COMMUNITY = ["subreddit", "id", "is_flair_required", "flair"];

/** The settings that mean something for this post now, in the order of the catalog. */
export function fieldsFor(
  rules: Rules,
  channel: NamedChannel,
  post: Outgoing,
  media: MediaById,
): Field[] {
  // The link of a link preview is all there is to it. So it is offered before there is a preview.
  const linkAttachment = post.settings.linkAttachment ?? { url: "" };
  const settings =
    channel.service === "buffer" ? { linkAttachment, ...post.settings } : post.settings;
  const known = rules.form(forRules(channel, { ...post, settings }, media));
  const fields = known.flatMap(({ path, label, check, used, required }): Field[] => {
    // The field of a list has its words already. The items of Postiz have fields of their own.
    const isWord = channel.service === "direct" && /\.\d+$/.test(path);
    const isShown = used && rules.isOffered(path) && !isOfCommunity(path) && !isWord;
    const kind = isShown && kindOf(channel, path, check, required);
    const field = {
      path,
      label: labelOf(path, label),
      isExtra: false,
      ...choicesFor(channel, path),
    };
    const options = field.options ?? optionsIn(path, check);
    const isPreview = path === "linkAttachment.url";
    return kind ? [{ ...field, kind, options, required: required && !isPreview }] : [];
  });
  return [
    ...fields,
    ...extraFields(
      rules,
      channel,
      known.map(({ path }) => path),
    ),
  ];
}

function isOfCommunity(path: string) {
  const [list, , , name = ""] = path.split(".");
  return list === COMMUNITIES && OF_COMMUNITY.includes(name);
}

function kindOf(channel: NamedChannel, path: string, check: Check, required: boolean): Kind | null {
  const { lookup, options } = choicesFor(channel, path);
  if (lookup || options) {
    return lookup?.several ? "tags" : "lookup";
  }
  if (path === COMMUNITIES) {
    return "communities";
  }
  if (check === "boolean") {
    return required ? "yes-no" : "flag";
  }
  if (check === "number" || check === "url" || check === "date") {
    return check;
  }
  if (check === "date_time") {
    return "moment";
  }
  if (typeof check !== "object") {
    return null;
  }
  if ("one_of" in check) {
    return "choice";
  }
  if ("url_with_number" in check) {
    return "url";
  }
  if ("after" in check) {
    return "moment";
  }
  if ("text" in check) {
    return (check.text.max ?? 0) > 300 ? "long" : "text";
  }
  return "list" in check || "max_total" in check ? (/\./.test(path) ? null : "words") : null;
}

function choicesFor(channel: NamedChannel, path: string): { lookup?: Lookup; options?: Option[] } {
  if (path === "boardServiceId" && channel.boards) {
    return { options: channel.boards.map(({ id, name }) => ({ value: id, label: name })) };
  }
  return { lookup: lookupFor(channel, path) };
}

function optionsIn(path: string, check: Check): Option[] | undefined {
  return typeof check === "object" && "one_of" in check
    ? check.one_of.map((value) => ({ value, label: readable(value, path) }))
    : undefined;
}

interface Property {
  type?: string;
  enum?: unknown[];
  description?: string;
  items?: { type?: string };
}

/** What Postiz has in its schema and the catalog does not have. */
function extraFields(rules: Rules, channel: NamedChannel, known: string[]): Field[] {
  const { properties = {}, required = [] } = (channel.schema ?? {}) as {
    properties?: Record<string, Property>;
    required?: string[];
  };
  return Object.entries(properties).flatMap(([path, property]): Field[] => {
    if (known.includes(path) || path === "__type" || !rules.isOffered(path)) {
      return [];
    }
    const isRequired = required.includes(path);
    const lookup = lookupFor(channel, path);
    const kind = lookup ? "lookup" : schemaKind(path, property, isRequired);
    const field = {
      path,
      label: labelOf(path, readable(path, "")),
      required: isRequired,
      help: property.description,
      lookup,
      options: property.enum?.map((value) => ({
        value: String(value),
        label: readable(String(value), path),
      })),
      isExtra: !isRequired,
    };
    return kind ? [{ ...field, kind }] : [];
  });
}

function schemaKind(path: string, property: Property, required: boolean): Kind | null {
  if (property.enum) {
    return "choice";
  }
  switch (property.type) {
    case "boolean":
      return required ? "yes-no" : "flag";
    case "number":
    case "integer":
      return "number";
    case "array":
      return property.items?.type === "string" ? "words" : null;
    case "string":
      if (/Date$/.test(path)) {
        return "date";
      }
      return /Time$/.test(path) ? "time" : /(url|link|canonical)$/i.test(path) ? "url" : "text";
    default:
      return null;
  }
}

/** What almost everybody wants. Everything else, such as who can see a video, the user has to decide. */
const USUAL: Settings = {
  post_type: "post",
  postType: "timeline",
  shouldShareToFeed: true,
  topicType: "STANDARD",
  who_can_reply_post: "everyone",
};

/** A statement about one post, which has to be true each time: how much AI wrote, and where the text was first. */
const OF_ONE_POST = ["ai_disclosure_level", "canonical", "sourceUrl"];

/**
 * What a channel starts with: the choices of the last post there. Texts, links and dates belong to one
 * post, so they are not taken over.
 */
export function initialSettings(rules: Rules | undefined, channel: NamedChannel): Settings {
  if (!rules) {
    return {};
  }
  const post = { segments: [], settings: channel.defaults, reminder: false };
  const settings: Settings = {};
  for (const { path, kind, options } of fieldsFor(rules, channel, post, new Map())) {
    if (path.includes(".") || OF_ONE_POST.includes(path)) {
      continue;
    }
    const last = channel.defaults[path];
    const usual = path === "type" ? usualType(options) : USUAL[path];
    if (kind === "communities" && Array.isArray(last)) {
      settings[path] = last.map(withoutTexts);
    } else if (["choice", "lookup", "tags", "flag", "yes-no"].includes(kind)) {
      settings[path] = last ?? usual;
    }
  }
  return Object.fromEntries(Object.entries(settings).filter(([, value]) => value != null));
}

function usualType(options: Option[] = []) {
  return options.find(({ value }) => value === "post" || value === "whats_new")?.value;
}

function withoutTexts(item: { value?: Settings }) {
  const { title, url, ...rest } = item.value ?? {};
  return { value: rest };
}

/**
 * What a copy of a post takes over: all settings, but not what has to be true each time, and not the dates of an event
 * or an offer that is over. Those dates are required, so the user has to choose them again.
 */
export function settingsForCopy(settings: Settings): Settings {
  const all = Object.entries(settings).filter(([name]) => !OF_ONE_POST.includes(name));
  const isDate = ([name]: [string, unknown]) => /Date$/.test(name);
  const isOver = all.filter(isDate).every(([, date]) => endOf(String(date)) < Date.now());
  const rest = all.filter((entry) => !(isOver && isDate(entry)));
  return Object.fromEntries(
    rest.map(([name, value]) => {
      const isGroup = typeof value === "object" && value !== null && !Array.isArray(value);
      return [name, isGroup ? settingsForCopy(value as Settings) : value];
    }),
  );
}

/** Some services have a time with the date, and the others mean the whole day. */
function endOf(date: string) {
  return Date.parse(date.includes("T") ? date : `${date}T23:59:59`);
}
