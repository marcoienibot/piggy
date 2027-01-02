import type { KnownGroup } from "../groups/groups";
import type { Post } from "../sync/db";

const LAST = "piggy.group";

/** The group that the user opened last in this browser. `undefined`: all accounts. */
export function rememberGroup(group?: KnownGroup) {
  try {
    if (group) {
      localStorage.setItem(LAST, group.id);
    } else {
      localStorage.removeItem(LAST);
    }
  } catch {
    // Without it, the next draft opens with another group.
  }
}

/** The one that a post opens with: the last one, or another one that has all its channels. */
export function groupFor({ channels }: Post, groups: KnownGroup[]): KnownGroup | undefined {
  const lastId = localStorage.getItem(LAST);
  const last = groups.filter(({ id }) => id === lastId);
  // Without a channel, every group would do.
  const others = channels.length > 0 ? groups : [];
  return [...last, ...others].find((group) => channels.every((id) => group.channels.includes(id)));
}
