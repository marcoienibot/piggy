import { editedAt } from "../sync/db";
import { isLive, isOpen, needsAttention, type Progress } from "./progress";
import type { PostWithProgress } from "./usePublishing";

/** Each has a page with this address. */
export const LISTS = ["drafts", "scheduled", "published"] as const;
export type List = (typeof LISTS)[number];
export type Lists = Record<List, PostWithProgress[]>;

/** What each page lists, in its order, with the progress that it shows. A post can be on two of them. */
export function listsOf(posts: PostWithProgress[]): Lists {
  return { drafts: drafts(posts), scheduled: scheduled(posts), published: published(posts) };
}

function drafts(posts: PostWithProgress[]) {
  const lastEdit = ({ row, post }: PostWithProgress) => editedAt(row.id, post);
  return posts
    .filter(({ progress }) => !progress.some(isLive))
    .sort((a, b) => lastEdit(b) - lastEdit(a));
}

function scheduled(posts: PostWithProgress[]) {
  return posts
    .map((entry) => only(entry, isOpen))
    .filter(({ progress }) => progress.length > 0)
    .sort((a, b) => dueAt(a) - dueAt(b));
}

function published(posts: PostWithProgress[]) {
  return posts
    .filter(({ progress }) => progress.some(isOut))
    .sort((a, b) => publishedAt(b) - publishedAt(a))
    .map((entry) => only(entry, isLive));
}

function only(entry: PostWithProgress, isShown: (progress: Progress) => boolean) {
  const { post, progress } = entry;
  const shown = progress.filter((one) => isShown(one) || needsAttention(one, post));
  return { ...entry, progress: shown };
}

/** What goes out at once comes before everything that has a time. */
export function dueAt({ progress }: PostWithProgress) {
  return Math.min(...progress.map(({ due_at }) => due_at ?? 0));
}

/** When a post last got to a channel, so that what went out just now is at the top. */
function publishedAt({ progress }: PostWithProgress) {
  const times = progress.filter(isOut).map(({ published_at, due_at }) => published_at ?? due_at);
  return Math.max(...times.map((time) => time ?? 0));
}

function isOut({ state }: Progress) {
  return state === "published";
}
