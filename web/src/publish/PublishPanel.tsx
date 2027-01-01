import { useId, useRef, useState } from "react";
import { Link } from "react-router";
import { AltTextHint } from "../ai/AltTextHint";
import { describeSame, listed, type NamedChannel, sameAccounts } from "../channels/useChannels";
import { useOffline } from "../offline";
import type { PostRules } from "../people/people";
import type { Rules } from "../rules/useRules";
import { db, getRow, type Post, view } from "../sync/db";
import { inOrder, publish } from "../sync/mutations";
import { isEqual, mediaOf } from "../sync/segments";
import { hasUnsaved } from "../sync/unsaved";
import { useAction } from "../useAction";
import type { Finding, Target } from "./check";
import { deliveryFor, isBlank, type MediaById, withoutNewsOfAi } from "./content";
import { Findings } from "./Findings";
import { WEEKS } from "./nextFree";
import { formatTime, now, timeZone, toLocalInput } from "./time";
import { loadNextFree, useNextFree } from "./useNextFree";
import { loadMediaOf } from "./usePublishing";
import type { Choice, useWhen } from "./useWhen";

interface Props {
  id: string;
  post: Post;
  rules: PostRules;
  media: MediaById;
  targets: Target[];
  /** The channels that have the post already. */
  published: NamedChannel[];
  findings: Finding[];
  plan: ReturnType<typeof useWhen>;
  onGoTo: (finding: Finding) => void;
  /** Takes the user to something that they have not seen, and returns whether there is anything. */
  showUnseen: () => boolean;
}

export function PublishPanel(props: Props) {
  const { id, post, rules, media, targets, published, findings, plan, onGoTo, showUnseen } = props;
  const { choice, time, due } = plan;
  const isLater = choice !== "now";
  const next = useNextFree(id);
  // Nobody has to be told that a draft is empty while they start to write it.
  const [hasTried, setHasTried] = useState(false);
  const { busy, error, run, clearError } = useAction();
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

  function choose(choice: Choice, agreed?: number) {
    // It can be a question about the time that was chosen before.
    clearError();
    plan.choose(choice, agreed);
  }

  function submit() {
    setHasTried(true);
    if (errors.length > 0) {
      heading.current?.focus();
      return;
    }
    run(async () => {
      const chosen = choice === "later" ? secondsOf(time, due) : null;
      const contentFor = (post: Post, media: MediaById) =>
        channels
          .filter(({ id }) => post.channels.includes(id))
          .map((channel) => deliveryFor(rules, channel, post, media));
      const shown = contentFor(post, media);
      await inOrder(async () => {
        if (hasUnsaved()) {
          throw new Error(
            "This was not published, because this browser could not store your last change.",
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
        const at = choice === "next" ? await agreedTime() : chosen;
        // Not before it is the turn of this, because the last words of the user count as seen by then.
        if (showUnseen()) {
          return;
        }
        await publish(db, id, { at, deliveries: shown });
        plan.forget();
      });
    });
  }

  /** The time that the user has chosen, if the page still shows it and it is still the next free one. */
  async function agreedTime() {
    const free = await loadNextFree(db, id);
    if (free === undefined) {
      throw new Error("None of your posting times is free. Choose another time.");
    }
    if (free !== plan.agreed || free !== next?.due) {
      plan.agree(free);
      throw new Error(
        `The next free time is now ${formatTime(free)}. Press the button again if that is fine.`,
      );
    }
    return free;
  }

  const isShown = hasTried || !targets.every(({ outgoing }) => isBlank(outgoing.segments));
  return (
    <section className="panel publish" aria-labelledby={titleId}>
      <h2 ref={heading} id={titleId} tabIndex={-1}>
        {errors.length > 0 && isShown ? "Before you can publish" : "Publish"}
      </h2>
      {isShown && <Findings findings={findings} onGoTo={onGoTo} />}
      <Duplicates rules={rules} channels={channels} published={published} />
      <fieldset>
        <legend>When</legend>
        <label className="check">
          <input
            type="radio"
            name="when"
            checked={choice === "now"}
            onChange={() => choose("now")}
          />
          Now
        </label>
        {/* It stays if another device has removed the last posting time. */}
        {(next?.hasTimes || choice === "next") && (
          <label className="check">
            <input
              type="radio"
              name="when"
              checked={choice === "next"}
              onChange={() => choose("next", next?.due)}
            />
            Next free time
            {next && `: ${next.due ? formatTime(next.due) : `none in the next ${WEEKS} weeks`}`}
          </label>
        )}
        <label className="check">
          <input
            type="radio"
            name="when"
            checked={choice === "later"}
            onChange={() => choose("later")}
          />
          Later
        </label>
      </fieldset>
      {choice === "later" && (
        <div className="field">
          <label htmlFor={timeId}>Date and time</label>
          <input
            id={timeId}
            type="datetime-local"
            value={time}
            min={toLocalInput(new Date())}
            onChange={({ currentTarget }) => plan.setTime(currentTarget.value)}
          />
          <p className="muted">In the time zone of this device: {timeZone()}.</p>
          {next && !next.hasTimes && (
            <p className="muted">
              Do you post at the same times each week? Add them in the{" "}
              <Link to="/settings">settings</Link>, and Piggy finds the next free one for you.
            </p>
          )}
        </div>
      )}
      {isLater && (
        <>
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
      <button
        type="button"
        className="button"
        // The end of a double click, and a key that is held down, come before anybody has read an answer.
        onClick={({ detail }) => detail < 2 && submit()}
        onKeyDown={(event) => event.key === "Enter" && event.repeat && event.preventDefault()}
        aria-busy={busy}
      >
        {labelFor(isLater, isReminder, channels)}
      </button>
    </section>
  );
}

/** `time` is the value of a `datetime-local` field, and `due` is what it stands for, unless the user has typed it. */
function secondsOf(time: string, due?: number) {
  const date = due ? new Date(due * 1000) : new Date(time);
  const seconds = Math.floor(date.getTime() / 1000);
  if (!(seconds > now())) {
    throw new Error("Choose a time in the future.");
  }
  // Only what somebody types can be a time that does not exist.
  if (!due && toLocalInput(date) !== time) {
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

function Duplicates(props: { rules: Rules; channels: NamedChannel[]; published: NamedChannel[] }) {
  const { rules, channels, published } = props;
  const groups = sameAccounts([...channels, ...published], rules).filter((group) =>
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
