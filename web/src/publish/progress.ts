import { isManual } from "../channels/manual";
import type { Asked, Channel, Content, Delivery, Named, Post, Publish, Waiting } from "../sync/db";

/** How far a post got on one channel, including what only this browser knows. */
export interface Progress extends Asked {
  /** `waiting`: the server does not know yet that it should publish this. */
  state: "waiting" | Delivery["state"];
  /** Unix seconds, like all times here. */
  requested_at: number;
  /** `null`: at once. */
  due_at: number | null;
  /** The time before that, as long as the server has not confirmed the new one. `null`: it can have one of several. */
  old_due_at?: number | null;
  published_at: number | null;
  reminder: boolean;
  /** It is being taken back. */
  canceling: boolean;
  /** The user said what became of it, and the server does not know yet. */
  resolving: boolean;
  error: string | null;
  retry_at: number | null;
  check_at: number | null;
  url: string | null;
  /** The posts of a thread that are out, if Piggy publishes them itself. */
  parts?: string[];
  /** The network has a draft that becomes the post. */
  draft?: Delivery["draft"];
  content: Content;
  texts_with_names?: Delivery["texts_with_names"];
}

/** `waiting` are the changes of this post that the server did not answer yet. */
export function progressOf(deliveries: Delivery[], waiting: Waiting[]): Progress[] {
  const changes = waiting.map(({ change }) => change);
  const requests = changes.filter((change) => change.type === "publish").flatMap(progressOfRequest);
  const known = deliveries.map((delivery) => {
    // In its place, so that the channel does not move on the page. Those that are live stay, and the request is refused.
    const request = requests.find(({ channel }) => channel === delivery.channel);
    return request && !isLive(delivery) ? request : withoutPost(delivery);
  });
  const isKnown = ({ channel }: Progress) => known.some((one) => one.channel === channel);
  const all = [...known, ...requests.filter((request) => !isKnown(request))];
  const moved = all.map((progress) => changes.reduce(withNewTime, progress));
  return moved.map((progress) => ({
    ...progress,
    canceling:
      progress.canceling ||
      changes.some(
        (change) =>
          change.type === "unschedule" &&
          change.deliveries.some((asked) => isAbout(asked, progress)),
      ),
    resolving: changes.some(
      (change) => change.type === "resolve_delivery" && isAbout(change, progress),
    ),
  }));
}

function withoutPost({ post, ...delivery }: Delivery): Progress {
  return { ...delivery, resolving: false };
}

function progressOfRequest(request: { id: string } & Publish): Progress[] {
  const { id, at, requested_at, deliveries } = request;
  return deliveries.map(({ channel, reminder, texts_with_names, ...content }) => ({
    channel,
    request: id,
    state: "waiting",
    requested_at: Math.floor(requested_at / 1000),
    due_at: at,
    published_at: null,
    reminder,
    canceling: false,
    resolving: false,
    error: null,
    retry_at: null,
    check_at: null,
    url: null,
    content,
    texts_with_names,
  }));
}

/** Unless the server has something else there by now. Then it refuses the new time. */
function withNewTime(progress: Progress, change: Waiting["change"]): Progress {
  if (
    change.type !== "reschedule" ||
    !isHere(progress) ||
    !change.deliveries.some((asked) => isAbout(asked, progress))
  ) {
    return progress;
  }
  return {
    ...progress,
    request: change.id,
    requested_at: Math.floor(change.requested_at / 1000),
    due_at: change.at,
    // An earlier new time that still waits can have been sent, and then nobody knows whether it arrived.
    old_due_at: progress.old_due_at === undefined ? progress.due_at : null,
  };
}

/** As the server sees it. */
function isAbout(asked: Named, { channel, request }: Asked) {
  const requests = [asked.request, ...(asked.earlier ?? [])];
  return asked.channel === channel && requests.includes(request);
}

/** Whether nothing was published, moved or taken back since the user saw `asked`. */
export function isUnchanged(asked: Asked[], progress: Asked[]) {
  const isThere = (one: Asked) => progress.some((other) => isAbout(one, other));
  return asked.length === progress.length && asked.every(isThere);
}

/** It may be on the platform, or get there. So it cannot be published again. */
export function isLive({ state }: Pick<Progress, "state">) {
  return state !== "failed" && state !== "canceled";
}

/** It was taken back, and the network still has the draft of it, which can still become the post. */
export function leavesDraft({ state, channel, draft }: Progress, post: Post) {
  return state === "canceled" && Boolean(draft) && post.channels.includes(channel);
}

/** It is on its way, so the post must not change. */
export function isOpen({ state }: Pick<Progress, "state">) {
  return isLive({ state }) && state !== "published";
}

/** Nobody but Piggy has it. */
function isHere({ state }: Pick<Progress, "state">) {
  return state === "waiting" || state === "pending";
}

/**
 * Piggy waits for the time itself, so it can also wait for another one. Buffer and Postiz would have to delete the post and
 * get it again.
 */
export function canMove(progress: Progress, { service }: Pick<Channel, "service">) {
  const { due_at, canceling, resolving } = progress;
  return service === "direct" && isHere(progress) && due_at !== null && !canceling && !resolving;
}

/** When the post goes out where it still waits. `null` if that is not one time. */
export function plannedTime(progress: Progress[]) {
  const waiting = progress.filter(
    (one) => (isHere(one) || one.state === "scheduled") && !one.canceling,
  );
  const [first = null, ...others] = waiting.map(({ due_at }) => due_at);
  return others.every((at) => at === first) ? first : null;
}

/** There is still time to stop it. The service publishes it on its own once it is due. */
export function canTakeBack(progress: Progress, now: number) {
  const { state, due_at, canceling, resolving } = progress;
  const isEarly = state === "scheduled" && due_at !== null && due_at > now + 60;
  const isOver = canceling || resolving;
  return !isOver && (isHere(progress) || isEarly || isOverdue(progress, now));
}

/** A thread of which Piggy could only publish the beginning. */
export function isCutOff({
  state,
  parts = [],
  content,
}: Pick<Progress, "state" | "parts" | "content">) {
  return state === "published" && parts.length > 0 && parts.length < content.segments.length;
}

/** Nobody looks for the rest of the thread any more, and Piggy does not send it by itself. */
export function hasStopped(progress: Pick<Progress, "state" | "parts" | "content" | "check_at">) {
  return isCutOff(progress) && progress.check_at === null;
}

/** The service has it, and should have published it an hour ago. */
export function isOverdue({ state, due_at, requested_at }: Progress, now: number) {
  return state === "scheduled" && now >= (due_at ?? requested_at) + 3600;
}

/**
 * Piggy publishes this itself, and starts at most 15 minutes late. So it was not running, or it is still uploading, which
 * can take until an hour after the time, or this browser has not heard of it yet.
 */
export function isMissed(progress: Progress, channel: Way, now: number) {
  const { state, due_at, requested_at } = progress;
  const isInPiggy = state === "pending" || state === "submitting";
  const isByPiggy = channel.service === "direct" && !isManual(channel);
  return isByPiggy && isInPiggy && now > (due_at ?? requested_at) + 15 * 60;
}

type Way = Pick<Channel, "service" | "reminders">;

/**
 * It is time to publish this by hand. The server says so with `unknown`, but this browser also knows it without the server,
 * and the user does not need that one to publish.
 */
export function isDueByHand(progress: Progress, channel: Way, now: number) {
  const { state, due_at, check_at, canceling, resolving } = progress;
  // After a loss, the server finds out whether it is time.
  const isAsked = state === "unknown" && check_at === null;
  const isDue = isAsked || due_at === null || due_at <= now;
  return isManual(channel) && isOpen(progress) && isDue && !canceling && !resolving;
}

/** Piggy publishes this itself, but the account was removed or does not accept the login. */
export function isBlocked({ state }: Pick<Progress, "state">, channel: Channel) {
  return state === "pending" && channel.service === "direct" && channel.state !== "ready";
}

/** Piggy finds out in a moment whether the service has it. */
export function isBeingLookedFor({ state, check_at }: Progress, now: number) {
  return state === "unknown" && check_at !== null && Math.abs(check_at - now) < 60;
}

/** Nothing happens any more unless the user does something. */
export function needsAttention(progress: Progress, post: Post) {
  const { state, channel } = progress;
  // The user can take the channel out of the post, and is done with it then.
  const isChosen = post.channels.includes(channel);
  return state === "unknown" || ((state === "failed" || hasStopped(progress)) && isChosen);
}
