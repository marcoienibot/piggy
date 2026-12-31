import { useId, useRef, useState } from "react";
import { AltTextHint } from "../ai/AltTextHint";
import { describeSame, listed, type NamedChannel, sameAccounts } from "../channels/useChannels";
import { useOffline } from "../offline";
import type { Rules } from "../rules/useRules";
import { db, getRow, type Post, view } from "../sync/db";
import { inOrder, publish } from "../sync/mutations";
import { isEqual, mediaOf } from "../sync/segments";
import { hasUnsaved } from "../sync/unsaved";
import { useAction } from "../useAction";
import type { Finding, Target } from "./check";
import { deliveryFor, isBlank, type MediaById, outgoing, withoutNewsOfAi } from "./content";
import { Findings } from "./Findings";
import { now, timeZone, toLocalInput } from "./time";
import { loadMediaOf } from "./usePublishing";

interface Props {
  id: string;
  post: Post;
  rules: Rules;
  media: MediaById;
  targets: Target[];
  /** The channels that have the post already. */
  published: NamedChannel[];
  findings: Finding[];
  onGoTo: (finding: Finding) => void;
  /** Takes the user to something that they have not seen, and returns whether there is anything. */
  showUnseen: () => boolean;
}

export function PublishPanel(props: Props) {
  const { id, post, rules, media, targets, published, findings, onGoTo, showUnseen } = props;
  const [isLater, setIsLater] = useState(false);
  const [time, setTime] = useState(() => toLocalInput(nextHour()));
  // Nobody has to be told that a draft is empty while they start to write it.
  const [hasTried, setHasTried] = useState(false);
  const { busy, error, run } = useAction();
  const heading = useRef<HTMLHeadingElement>(null);
  const [titleId, timeId] = [useId(), useId()];
  const isOffline = useOffline();

  const channels = targets.map(({ channel }) => channel);
  const errors = findings.filter(({ problem }) => problem.severity === "error");
  const isReminder = targets.every(({ outgoing }) => outgoing.reminder);
  // Piggy keeps these until their time, and still publishes them a bit later.
  const kept = channels.filter(({ service }) => service === "direct");
  // The names of the accounts, because another one on the same network can be with Buffer or Postiz.
  const itself = listed(kept.map(({ label }) => label));
  const isMixed = isLater && kept.length > 0 && kept.length < channels.length;
  const limit = kept.length === channels.length ? "more than 15 minutes after" : "after";
  const deadline = isLater ? `${limit} the time you chose` : "more than 15 minutes from now";

  function submit() {
    setHasTried(true);
    if (errors.length > 0) {
      heading.current?.focus();
      return;
    }
    run(async () => {
      const at = isLater ? secondsOf(time) : null;
      const contentFor = (post: Post, media: MediaById) =>
        channels
          .filter(({ id }) => post.channels.includes(id))
          .map((channel) => deliveryFor(rules, channel, outgoing(post, channel), media));
      const shown = contentFor(post, media);
      await inOrder(async () => {
        if (hasUnsaved()) {
          throw new Error(
            "This was not published, because this browser could not store what you see.",
          );
        }
        const latest = view(await getRow(db, "post", id)) ?? post;
        const files = await loadMediaOf(latest);
        if (!isEqual(contentFor(latest, files), shown)) {
          const isOnlyByAi = isEqual(contentFor(latest, withoutNewsOfAi(files, shown)), shown);
          throw new Error(
            isOnlyByAi
              ? "The AI has just written an alt text. Look at it, and then publish."
              : "The post was changed just now. Look at it again before you publish it.",
          );
        }
        // Not before it is the turn of this, because the last words of the user count as seen by then.
        if (showUnseen()) {
          return;
        }
        await publish(db, id, { at, deliveries: shown });
      });
    });
  }

  const isShown = hasTried || !targets.every(({ outgoing }) => isBlank(outgoing.segments));
  return (
    <section className="panel" aria-labelledby={titleId}>
      <h2 ref={heading} id={titleId} tabIndex={-1}>
        {errors.length > 0 && isShown ? "Before you can publish" : "Publish"}
      </h2>
      {isShown && <Findings findings={findings} onGoTo={onGoTo} />}
      <Duplicates channels={channels} published={published} />
      <fieldset>
        <legend>When</legend>
        <label className="check">
          <input type="radio" name="when" checked={!isLater} onChange={() => setIsLater(false)} />
          Now
        </label>
        <label className="check">
          <input type="radio" name="when" checked={isLater} onChange={() => setIsLater(true)} />
          Later
        </label>
      </fieldset>
      {isLater && (
        <>
          <div className="field">
            <label htmlFor={timeId}>Date and time</label>
            <input
              id={timeId}
              type="datetime-local"
              value={time}
              min={toLocalInput(new Date())}
              onChange={({ currentTarget }) => setTime(currentTarget.value)}
            />
            <p className="muted">In the time zone of this device: {timeZone()}.</p>
          </div>
          <Slots channels={channels} />
          {kept.length > 0 && (
            <p>Piggy publishes to {itself} by itself, so it has to be running at that time.</p>
          )}
        </>
      )}
      {isOffline && (
        <p className="muted">
          You are offline, so Piggy publishes this when it can be reached. If that is {deadline}, it
          asks you again.
          {isMixed && ` Only on ${itself}, it still goes out up to 15 minutes late.`}
        </p>
      )}
      <AltTextHint images={targets.flatMap(({ outgoing }) => mediaOf(outgoing.segments))} />
      <p role="alert" className="error">
        {error}
      </p>
      <button type="button" className="button" onClick={submit} aria-busy={busy}>
        {labelFor(isLater, isReminder, channels)}
      </button>
    </section>
  );
}

/** `time` is the value of a `datetime-local` field. */
function secondsOf(time: string) {
  const date = new Date(time);
  const seconds = Math.floor(date.getTime() / 1000);
  if (!(seconds > now())) {
    throw new Error("Choose a time in the future.");
  }
  if (toLocalInput(date) !== time) {
    throw new Error("The clocks change on that day, and this time is skipped. Choose another one.");
  }
  return seconds;
}

function labelFor(isLater: boolean, isReminder: boolean, channels: NamedChannel[]) {
  const where = channels.length === 1 ? channels[0]?.platformName : `${channels.length} channels`;
  if (isReminder) {
    return isLater ? "Schedule the reminder" : "Send the reminder now";
  }
  return isLater ? `Schedule for ${where}` : `Publish now on ${where}`;
}

function Duplicates(props: { channels: NamedChannel[]; published: NamedChannel[] }) {
  const { channels, published } = props;
  const groups = sameAccounts([...channels, ...published]).filter((group) =>
    group.some((channel) => channels.includes(channel)),
  );
  return describeSame(groups).map((sentence) => (
    <p key={sentence} className="warning">
      {sentence} The post would appear there twice.
    </p>
  ));
}

/** Buffer keeps a limited number of scheduled posts for each channel. */
function Slots({ channels }: { channels: NamedChannel[] }) {
  const limited = channels.flatMap(({ id, label, slots }) =>
    slots ? [{ id, label, left: Math.max(slots.limit - slots.used, 0), limit: slots.limit }] : [],
  );
  if (limited.length === 0) {
    return null;
  }
  return (
    <ul className="muted">
      {limited.map(({ id, label, left, limit }) => (
        <li key={id} className={left === 0 ? "warning" : ""}>
          {label}: {left} of {limit} places for scheduled posts are free.
        </li>
      ))}
    </ul>
  );
}

function nextHour() {
  const date = new Date();
  date.setHours(date.getHours() + 1, 0, 0, 0);
  // Five minutes would be too short to think about it.
  if (date.getTime() - Date.now() < 15 * 60_000) {
    date.setHours(date.getHours() + 1);
  }
  return date;
}
