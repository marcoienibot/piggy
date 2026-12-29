import type { Settings } from "../../sync/db";

/** What the settings have at a path such as `subreddit.0.value.title`. */
export function valueAt(settings: unknown, path: string): unknown {
  let value = settings;
  for (const key of path.split(".")) {
    if (typeof value !== "object" || value === null) {
      return undefined;
    }
    value = (value as Settings)[key];
  }
  return value;
}

/**
 * The change that puts `value` at a path: a whole setting, because settings are merged by their first
 * key. `null` removes what is there, and the objects that are empty without it.
 */
export function changeAt(settings: Settings, path: string, value: unknown): Settings {
  const [first = "", ...rest] = path.split(".");
  return { [first]: placed(settings[first], rest, value) };
}

function placed(current: unknown, path: string[], value: unknown): unknown {
  const [key, ...rest] = path;
  if (key === undefined) {
    return value;
  }
  if (Array.isArray(current)) {
    return current.map((item, index) => (String(index) === key ? placed(item, rest, value) : item));
  }
  const entries = Object.entries({
    ...(current as Settings | undefined),
    [key]: placed((current as Settings | undefined)?.[key], rest, value),
  }).filter(([, value]) => value !== null);
  return entries.length > 0 ? Object.fromEntries(entries) : null;
}
