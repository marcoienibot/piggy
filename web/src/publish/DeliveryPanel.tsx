import type { MouseEvent, ReactNode } from "react";
import { useNavigate } from "react-router";
import { ChannelName } from "../channels/ChannelName";
import {
  type Channels,
  channelOf,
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
import { isChanged, type MediaById } from "./content";
import { describe, obstacleTo, toneOf } from "./describe";
import { focusAround, focusOnHeading } from "./focus";
import { useCanLook, useLinkTo } from "./lookup";
import {
  canTakeBack,
  hasStopped,
  isBeingLookedFor,
  isLive,
  isOpen,
  isOverdue,
  leavesDraft,
  needsAttention,
  type Progress,
} from "./progress";
import { formatTime, useNow } from "./time";

interface Props {
  id: string;
  post: Post;
  progress: Progress[];
  channels: Channels;
  media: MediaById;
  rules?: PostRules;
}

/** What became of the post on every channel, and what the user can do about it. */
export function DeliveryPanel({ id, post, progress, channels, media, rules }: Props) {
  const now = useNow();
  const shown = progress.filter(
    (one) => isLive(one) || needsAttention(one, post) || leavesDraft(one, post),
  );
  if (shown.length === 0) {
    return null;
  }
  const stoppable = shown.filter((one) => canTakeBack(one, now));
  const isLocked = shown.some(isOpen);
  return (
    <section className="panel" aria-label="Where it is" tabIndex={-1}>
      <ul className="deliveries">
        {shown.map((one) => (
          <DeliveryItem
            key={one.channel}
            id={id}
            progress={one}
            channel={channelOf(channels, one.channel)}
            now={now}
            {...{ post, media, rules, isLocked }}
          />
        ))}
      </ul>
      {shown.some((one) => isOverdue(one, now)) && <Overdue />}
      {stoppable.length > 0 && <TakeBack id={id} progress={stoppable} />}
    </section>
  );
}

interface ItemProps extends Omit<Props, "progress" | "channels"> {
  progress: Progress;
  channel: NamedChannel;
  now: number;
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
          Open it on {channel.platformName}
        </a>
      )}
      {state === "unknown" && <Uncertain {...props} />}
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
  const { id, post, progress, channel, media, rules, now, isLocked } = props;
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
        {isLocked && canRetry && isOld === false && <Retry id={id} progress={progress} now={now} />}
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
          Copy the missing posts to a new draft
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

/** Hands over the same again. To change something, the user has to unschedule the other channels. */
function Retry({ id, progress, now }: { id: string; progress: Progress; now: number }) {
  const { channel, content, texts_with_names, reminder, due_at } = progress;
  const delivery = { channel, reminder, ...content, texts_with_names };
  const at = due_at !== null && due_at > now ? due_at : null;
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
          Open it on {channel.platformName}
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

function TakeBack({ id, progress }: { id: string; progress: Progress[] }) {
  const notify = useNotify();
  const isOffline = useOffline();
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
      {isHere && isOffline && (
        <span className="muted">It is sent as soon as Piggy can be reached.</span>
      )}
    </div>
  );
}
