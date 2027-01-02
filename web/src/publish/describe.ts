import { isManual } from "../channels/manual";
import type { NamedChannel } from "../channels/useChannels";
import type { Settings } from "../sync/db";
import { minuteOf } from "./nextFree";
import { isBlocked, isCutOff, isDueByHand, isMissed, isOverdue, type Progress } from "./progress";
import { formatTime } from "./time";

/** What the user reads about a post on one channel. `shown` is a time that they read above it, if it is for later. */
export function describe(
  progress: Progress,
  channel: NamedChannel,
  now: number,
  shown?: number,
): string {
  const { state, due_at, old_due_at, requested_at, published_at, check_at, reminder, canceling } =
    progress;
  const isLater = due_at !== null && due_at > now;
  const isShown = isLater && shown !== undefined && minuteOf(due_at) === minuteOf(shown);
  const forTime = isLater && !isShown ? ` for ${formatTime(due_at)}` : "";
  if (canceling) {
    return "Being taken back";
  }
  if (isManual(channel) && progress.resolving) {
    return "Marked as posted";
  }
  if (isDueByHand(progress, channel, now)) {
    return "Waiting for you to post it";
  }
  switch (state) {
    case "waiting":
      return due_at === null
        ? "Waiting to be sent"
        : `Waiting to be sent, for ${formatTime(due_at)}`;
    case "pending":
    case "submitting":
      if (old_due_at !== undefined) {
        return due_at === null
          ? "Waiting to be sent"
          : `Being moved to ${isShown ? "this time" : formatTime(due_at)}`;
      }
      if (isLater) {
        // Piggy keeps what it publishes itself until its time.
        const kept = isManual(channel) ? "Reminder" : "Scheduled";
        return `${channel.service === "direct" ? kept : "Being scheduled"}${forTime}`;
      }
      if (isMissed(progress, channel, now)) {
        return `Should have gone out ${formatTime(due_at ?? requested_at)}`;
      }
      return check_at !== null && check_at > now
        ? `Not published yet, next try ${formatTime(check_at)}`
        : "Going out now";
    case "scheduled":
      if (isOverdue(progress, now)) {
        return `Should have gone out ${formatTime(due_at ?? requested_at)}`;
      }
      if (!isLater) {
        return "Going out now";
      }
      return `${reminder ? "Reminder" : "Scheduled"}${forTime}`;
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

/** Why a post that Piggy keeps does not go out at its time, unless the user does something before. */
export function obstacleTo(progress: Progress, channel: NamedChannel) {
  if (!isBlocked(progress, channel)) {
    return null;
  }
  const advice =
    channel.state === "gone"
      ? "This account is not connected any more. Add it again in the settings."
      : channel.note;
  return `${advice} Otherwise this does not go out.`;
}

/** Not everything that went out is public already, or all of it. */
function resultOf(progress: Progress, channel: NamedChannel) {
  const { platform, platformName } = channel;
  const { reminder, content } = progress;
  const { settings } = content;
  if (isCutOff(progress)) {
    return "Published in part";
  }
  // Postiz only hands it to the TikTok app, where the user has to publish it.
  if (settings.content_posting_method === "UPLOAD") {
    return "Sent to your TikTok inbox";
  }
  if (isDraft(platform, settings)) {
    return `Saved as a draft on ${platformName}`;
  }
  // Only what the user has published by hand, and said so, is published there.
  return reminder && !isManual(channel) ? "Reminder sent" : "Published";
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
export function toneOf(
  progress: Progress,
  channel: NamedChannel,
  now: number,
): "good" | "bad" | "busy" {
  const { state } = progress;
  const isLost = isCutOff(progress) || isMissed(progress, channel, now);
  // On a manual channel, the user knows it.
  const isUnclear = state === "unknown" && !isManual(channel);
  if (state === "failed" || isUnclear || isLost) {
    return "bad";
  }
  return state === "published" ? "good" : "busy";
}
