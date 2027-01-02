import { useLiveQuery } from "dexie-react-hooks";
import {
  type MouseEvent,
  type ReactNode,
  useEffect,
  useEffectEvent,
  useRef,
  useState,
} from "react";
import { flushSync } from "react-dom";
import { useNavigate } from "react-router";
import { ChannelName } from "../channels/ChannelName";
import { isManual } from "../channels/manual";
import {
  type Channels,
  channelOf,
  listed,
  type NamedChannel,
  SERVICE_NAMES,
} from "../channels/useChannels";
import { checkDeliveries } from "../connections/api";
import { useNotify } from "../Notice";
import { useOffline } from "../offline";
import type { PostRules } from "../people/people";
import { db, type Post } from "../sync/db";
import {
  copyRest,
  inOrder,
  publish,
  removeChannel,
  resolveDelivery,
  unschedule,
} from "../sync/mutations";
import { useAction } from "../useAction";
import { ByHand } from "./ByHand";
import { ChangeTime } from "./ChangeTime";
import { isChanged, type MediaById } from "./content";
import { describe, obstacleTo, toneOf } from "./describe";
import { focusAround, focusOnHeading } from "./focus";
import { useCanLook, useLinkTo } from "./lookup";
import {
  canMove,
  canTakeBack,
  hasStopped,
  isBeingLookedFor,
  isDueByHand,
  isLive,
  isOpen,
  isOverdue,
  isUnchanged,
  leavesDraft,
  needsAttention,
  type Progress,
  plannedTime,
} from "./progress";
import { formatTime } from "./time";
import { loadProgress } from "./usePublishing";

interface Props {
  id: string;
  post: Post;
  progress: Progress[];
  channels: Channels;
  media: MediaById;
  rules?: PostRules;
  now: number;
}

/** What became of the post on every channel, and what the user can do about it. */
export function DeliveryPanel({ id, post, progress, channels, media, rules, now }: Props) {
  const movable = movableOf(progress, channels);
  const form = useTimeForm(id, movable, channels);
  const shown = progress.filter(
    (one) => isLive(one) || needsAttention(one, post) || leavesDraft(one, post),
  );
  // While the server answers the first request, this browser can know nothing of the post for a moment.
  if (shown.length === 0 && !form.chosen) {
    return null;
  }
  const isDue = (one: Progress) => isDueByHand(one, channelOf(channels, one.channel), now);
  // Those that are due have their own buttons.
  const stoppable = shown.filter((one) => canTakeBack(one, now) && !isDue(one));
  const isLocked = shown.some(isOpen);
  return (
    <section ref={form.panel} className="panel" aria-label="Where it is" tabIndex={-1}>
      <ul className="deliveries">
        {shown.map((one) => (
          <DeliveryItem
            key={one.channel}
            id={id}
            progress={one}
            channel={channelOf(channels, one.channel)}
            planned={plannedTime(shown)}
            {...{ post, media, rules, now, isLocked }}
          />
        ))}
      </ul>
      {shown.some((one) => isOverdue(one, now)) && <Overdue />}
      {form.chosen ? (
        <ChangeTime
          id={id}
          progress={form.chosen}
          channels={form.chosen.map(({ channel }) => channelOf(channels, channel))}
          all={channels}
          action={form.action}
          onClose={form.close}
        />
      ) : (
        stoppable.length > 0 && (
          <TakeBack id={id} progress={stoppable} channels={channels}>
            {movable.length > 0 && (
              <button
                ref={form.opener}
                type="button"
                className="button secondary"
                onClick={form.open}
              >
                Change time
              </button>
            )}
          </TakeBack>
        )
      )}
    </section>
  );
}

/** Two times for one post would be a surprise, so it only moves as a whole. */
function movableOf(progress: Progress[], channels: Channels) {
  const open = progress.filter(isOpen);
  return open.every((one) => canMove(one, channelOf(channels, one.channel))) ? open : [];
}

/**
 * The user is choosing another time for what they saw when they began. That ends if it goes out, or if another device
 * changes it, because nobody has seen here what would get the new time then.
 */
function useTimeForm(id: string, movable: Progress[], channels: Channels) {
  const [seen, setSeen] = useState<Progress[]>();
  // An answer of the server changes two tables. `movable` can have only one of these changes for a moment.
  const current = useLiveQuery(
    async () => seen && { seen, progress: await loadProgress(id) },
    [id, seen],
  );
  const action = useAction();
  const panel = useRef<HTMLElement>(null);
  const opener = useRef<HTMLButtonElement>(null);
  const notify = useNotify();
  const giveUp = useEffectEvent(() => {
    setSeen(undefined);
    notify({
      text: "The time was not changed. The post is going out, or it was changed on another device.",
    });
    // The form had the focus, and is gone.
    if (document.activeElement === document.body) {
      panel.current ? panel.current.focus() : focusOnHeading();
    }
  });
  // To save it is a change too.
  const isOver =
    current !== undefined &&
    current.seen === seen &&
    !action.busy &&
    !isUnchanged(current.seen, movableOf(current.progress, channels));
  useEffect(() => {
    if (isOver) {
      giveUp();
    }
  }, [isOver]);
  return {
    chosen: isOver ? undefined : seen,
    action,
    panel,
    opener,
    open() {
      action.clearError();
      setSeen(movable);
    },
    close() {
      flushSync(() => setSeen(undefined));
      opener.current?.focus();
    },
  };
}

interface ItemProps extends Omit<Props, "progress" | "channels"> {
  progress: Progress;
  channel: NamedChannel;
  /** The time of the other channels, if they have one. */
  planned: number | null;
  /** The post cannot be changed now, because of other channels. */
  isLocked: boolean;
}

function DeliveryItem(props: ItemProps) {
  const { progress, channel, now, post } = props;
  const { state, error, url } = progress;
  const obstacle = obstacleTo(progress, channel);
  return (
    <li tabIndex={-1}>
      {/* Screen readers say it when it changes, with the name of the channel. */}
      <div className="fate" aria-live="polite" aria-atomic="true">
        <ChannelName channel={channel} />
        <p className={`status ${toneOf(progress, channel, now)}`}>
          {describe(progress, channel, now)}
        </p>
      </div>
      {obstacle ? <p className="error">{obstacle}</p> : error && <p>{error}</p>}
      {url && (
        <a className="post-link" href={url} target="_blank" rel="noreferrer">
          Open on {channel.platformName}
        </a>
      )}
      {/* Another request can have other files, and is not at the same link. */}
      {isDueByHand(progress, channel, now) && <ByHand key={progress.request} {...props} />}
      {state === "unknown" && !isManual(channel) && <Uncertain {...props} />}
      {(state === "failed" || leavesDraft(progress, post)) && <LeftDraft {...props} />}
      {state === "failed" && <Failed {...props} />}
      {hasStopped(progress) && <Stopped {...props} />}
    </li>
  );
}

function LeftDraft({ progress: { draft }, channel }: ItemProps) {
  return (
    draft && (
      <p className="muted">
        There is a draft of it on {channel.platformName}, which becomes the post if you publish it
        again. Publish it here, not there, because only Piggy gives it the right title and address.{" "}
        {draft.url && (
          <a href={draft.url} target="_blank" rel="noreferrer">
            Open the draft
          </a>
        )}
      </p>
    )
  );
}

function Failed(props: ItemProps) {
  const { id, post, progress, channel, media, rules, now, planned, isLocked } = props;
  const { retry_at } = progress;
  const canRetry = retry_at === null || retry_at <= now;
  // The server refuses a text that is not the one of the post any more.
  const isOld = rules && isChanged(rules, channel, post, media, progress);
  return (
    <>
      {!canRetry && <p className="muted">It can be tried again after {formatTime(retry_at)}.</p>}
      {isLocked && isOld && (
        <p className="muted">
          The post was changed since then. To publish it on {channel.platformName}, unschedule the
          other channels, or wait until they are out.
        </p>
      )}
      <div className="actions">
        {!isLocked && <span className="muted">Change it below and publish it again, or</span>}
        {isLocked && canRetry && isOld === false && <Retry {...{ id, progress, now, planned }} />}
        <button
          type="button"
          className="button secondary"
          onClick={() => {
            focusOnHeading();
            inOrder(() => removeChannel(db, id, channel.id));
          }}
        >
          Leave out {channel.platformName}
        </button>
      </div>
    </>
  );
}

/** Sending the rest later could repeat a post, or answer to one that was deleted. So the user decides. */
function Stopped({ id, post, progress, channel }: ItemProps) {
  const navigate = useNavigate();
  const { busy, error, run } = useAction();
  return (
    <>
      <p className="muted">
        Piggy does not go on with this thread, but you can publish the missing posts as a new one.
        Look on {channel.platformName} first. If one of them is there after all, take it out of the
        copy.
      </p>
      <p role="alert" className="error">
        {error}
      </p>
      <div className="actions">
        <button
          type="button"
          className="button secondary"
          aria-busy={busy}
          onClick={() =>
            run(async () => navigate(`/drafts/${await inOrder(() => copyRest(db, id, progress))}`))
          }
        >
          Copy missing posts to a new draft
        </button>
        {needsAttention(progress, post) && (
          <button
            type="button"
            className="button secondary"
            onClick={({ currentTarget }) => {
              focusAround(currentTarget);
              inOrder(() => removeChannel(db, id, channel.id));
            }}
          >
            Leave it like this
          </button>
        )}
      </div>
    </>
  );
}

/**
 * Hands over the same again. To change something, the user has to unschedule the other channels. Only the time is that of
 * the others, because the post can have moved since.
 */
function Retry(props: Pick<ItemProps, "id" | "progress" | "now" | "planned">) {
  const { id, progress, now, planned } = props;
  const { channel, content, texts_with_names, reminder, due_at } = progress;
  const delivery = { channel, reminder, ...content, texts_with_names };
  const time = planned ?? due_at;
  const at = time !== null && time > now ? time : null;
  return (
    <button
      type="button"
      className="button secondary"
      onClick={({ currentTarget }) => {
        focusAround(currentTarget);
        inOrder(() => publish(db, id, { at, deliveries: [delivery] }));
      }}
    >
      {at === null ? "Publish it now" : "Schedule it again"}
    </button>
  );
}

/**
 * Only the user can find out, by looking at the platform. Before the post is due, only the service has it. What Piggy
 * publishes itself can only be on the platform.
 */
function Uncertain({ id, progress, channel, now }: ItemProps) {
  const action = useAction();
  const canLook = useCanLook(channel);
  const link = useLinkTo(channel);
  // In WordPress, the user finds the draft at the same address whatever somebody made of it.
  const page = channel.platform === "wordpress" && !progress.url && progress.draft?.url;
  const isDirect = channel.service === "direct";
  const service = SERVICE_NAMES[channel.service];
  const place = isDirect ? `on ${channel.platformName}` : `in ${service}`;
  if (progress.resolving) {
    return <p className="muted">Your answer is on its way to the server.</p>;
  }
  if (progress.canceling && progress.check_at !== null) {
    return (
      <>
        <p className="muted">
          Piggy looks {place} again by itself
          {!isDirect && ", and takes the post back if it is still there"}.
        </p>
        <AskAgain {...action} />
      </>
    );
  }
  if (isBeingLookedFor(progress, now)) {
    return (
      <p className="muted">
        Piggy looks {place} within a minute. Until then, there is nothing to do here.
      </p>
    );
  }
  const isDue = progress.due_at === null || progress.due_at <= now;
  const resolve = (published: boolean) => (event: MouseEvent) => {
    focusAround(event.currentTarget);
    action.run(() => inOrder(() => resolveDelivery(db, id, progress, published)));
  };
  const question = isDue
    ? `Is it on ${channel.label}? If it still waits in ${service}, do nothing here yet, and come back later.`
    : `Is it in ${service}? If it is there, it goes out from there.`;
  return (
    <>
      <p>
        {isDirect ? `Is it on ${channel.label}?` : question} Piggy does not publish it again before
        it knows.
      </p>
      {link && (
        <a className="post-link" href={link} target="_blank" rel="noreferrer">
          Open {channel.name} on {channel.platformName}
        </a>
      )}
      {page && (
        <a className="post-link" href={page} target="_blank" rel="noreferrer">
          Open on {channel.platformName}
        </a>
      )}
      <AskAgain {...action} isUseful={canLook}>
        {isDue && (
          <button type="button" className="button secondary" onClick={resolve(true)}>
            It was published
          </button>
        )}
        <button type="button" className="button secondary" onClick={resolve(false)}>
          {isDue && !isDirect ? "It is in neither place" : "It is not there"}
        </button>
      </AskAgain>
    </>
  );
}

/** One request asks about all of them. */
function Overdue() {
  return <AskAgain {...useAction()} />;
}

function AskAgain(
  props: ReturnType<typeof useAction> & { isUseful?: boolean; children?: ReactNode },
) {
  const { busy, error, run, isUseful = true, children } = props;
  return (
    <>
      <p role="alert" className="error">
        {error}
      </p>
      <div className="actions">
        {isUseful && (
          <button type="button" className="button secondary" onClick={() => run(checkDeliveries)}>
            {busy ? "Asking…" : "Ask again"}
          </button>
        )}
        {children}
      </div>
    </>
  );
}

function TakeBack(props: {
  id: string;
  progress: Progress[];
  channels: Channels;
  /** What the user can do instead. */
  children: ReactNode;
}) {
  const { id, progress, channels, children } = props;
  const notify = useNotify();
  const hint = hintFor(progress, channels, useOffline());
  const isHere = progress.every(({ state }) => state === "waiting");

  async function takeBack({ currentTarget }: MouseEvent) {
    focusAround(currentTarget);
    try {
      const asked = await inOrder(() => unschedule(db, id, progress));
      const isMaybeSent = asked.some(({ state }) => state === "waiting");
      if (isMaybeSent) {
        notify({
          text: "The server may have it already. Piggy asks it to take the post back, which can be too late.",
        });
      }
    } catch (error) {
      notify({ text: `That did not work. ${error}` });
    }
  }

  return (
    <div className="actions">
      <button type="button" className="button secondary" onClick={takeBack}>
        {isHere ? "Cancel" : "Unschedule to edit"}
      </button>
      {children}
      {hint && <span className="muted">{hint}</span>}
    </div>
  );
}

/** What the buttons do not say. */
function hintFor(progress: Progress[], channels: Channels, isOffline: boolean) {
  const holders = progress
    .filter(({ state }) => state === "scheduled")
    .map(({ channel }) => SERVICE_NAMES[channelOf(channels, channel).service]);
  if (holders.length > 0) {
    const names = [...new Set(holders)];
    const have = names.length > 1 ? "have" : "has";
    return `${listed(names)} ${have} this post, so you have to unschedule it to change its time.`;
  }
  if (!isOffline) {
    return null;
  }
  const [moved, ...others] = progress.filter(({ old_due_at }) => old_due_at !== undefined);
  if (moved) {
    const { due_at } = moved;
    // The accounts can have had different ones.
    const isSame = others.every(({ old_due_at }) => old_due_at === moved.old_due_at);
    const old_due_at = isSame && moved.old_due_at;
    const old = old_due_at ? `the old one, ${formatTime(old_due_at)}` : "the old one";
    const isByHand = progress.every(({ channel }) => isManual(channelOf(channels, channel)));
    const result = isByHand ? "it reminds you" : "the post goes out";
    // It can also be that only the answer got lost.
    const hint = `The new time is not confirmed yet. If Piggy does not have it, ${result} at ${old}.`;
    return isByHand || (old_due_at && (due_at ?? 0) > old_due_at)
      ? hint
      : `${hint} If Piggy gets the new one more than 15 minutes late, it does not publish the post, and asks you again.`;
  }
  const isHere = progress.every(({ state }) => state === "waiting");
  return isHere && "It is sent as soon as Piggy can be reached.";
}
