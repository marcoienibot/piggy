import type { NamedChannel } from "../channels/useChannels";
import type { Settings } from "../sync/db";
import { isOverdue, type Progress } from "./progress";
import { formatTime } from "./time";

/** What the user reads about a post on one channel. */
export function describe(progress: Progress, channel: NamedChannel, now: number): string {
  const { state, due_at, requested_at, published_at, reminder, canceling } = progress;
  const isLater = due_at !== null && due_at > now;
  if (canceling) {
    return "Being taken back";
  }
  switch (state) {
    case "waiting":
      return due_at === null
        ? "Waiting to be sent"
        : `Waiting to be sent, for ${formatTime(due_at)}`;
    case "pending":
    case "submitting":
      if (!isLater) {
        return "Going out now";
      }
      // Piggy keeps what it publishes itself until its time.
      return `${channel.service === "direct" ? "Scheduled" : "Being scheduled"} for ${formatTime(due_at)}`;
    case "scheduled":
      if (isOverdue(progress, now)) {
        return `Should have gone out ${formatTime(due_at ?? requested_at)}`;
      }
      if (!isLater) {
        return "Going out now";
      }
      return `${reminder ? "Reminder" : "Scheduled"} for ${formatTime(due_at)}`;
    case "published": {
      const at = published_at === null ? "" : ` ${formatTime(published_at)}`;
      return `${resultOf(progress, channel)}${at}`;
    }
    case "failed":
      return "Not published";
    case "unknown":
      return `Piggy does not know if it ${isLater ? "is scheduled" : "was published"}`;
    case "canceled":
      return "Taken back";
  }
}

/** Not everything that went out is public already. */
function resultOf({ reminder, content }: Progress, { platform, platformName }: NamedChannel) {
  const { settings } = content;
  // Postiz only hands it to the TikTok app, where the user has to publish it.
  if (settings.content_posting_method === "UPLOAD") {
    return "Sent to your TikTok inbox";
  }
  if (isDraft(platform, settings)) {
    return `Saved as a draft on ${platformName}`;
  }
  return reminder ? "Reminder sent" : "Published";
}

/** Whether Postiz leaves the last step to the user. It says that the post is published anyway. */
function isDraft(platform: string, settings: Settings) {
  switch (platform) {
    case "x":
      return settings.article_status === "draft";
    case "wordpress":
      return settings.status === "draft" || settings.status === "pending";
    case "medium":
      // The editors of a publication decide about it.
      return Boolean(settings.publication);
    default:
      return false;
  }
}

/** The color that goes with it. */
export function toneOf({ state }: Progress): "good" | "bad" | "busy" {
  if (state === "published") {
    return "good";
  }
  return state === "failed" || state === "unknown" ? "bad" : "busy";
}
