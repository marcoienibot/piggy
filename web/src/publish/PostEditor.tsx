import { useMemo, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { AiWork } from "../ai/AiWork";
import { type Channels, channelOf, hasAccount, type NamedChannel } from "../channels/useChannels";
import { Composer } from "../drafts/Composer";
import { threadOf } from "../drafts/thread";
import type { KnownGroup } from "../groups/groups";
import { PeopleInText } from "../people/PeopleInText";
import { type PostRules, usePostRules } from "../people/people";
import { loadRules } from "../rules/useRules";
import { NO_CHANNELS, type Post, type Row, view } from "../sync/db";
import { ChannelPicker } from "./ChannelPicker";
import { ChannelTabs, panelProps } from "./ChannelTabs";
import { type Finding, findingsOf, measure, targetFor } from "./check";
import { type MediaById, withoutNewsOfAi } from "./content";
import { DeliveryPanel } from "./DeliveryPanel";
import { focusOn, focusOnHeading, focusOnTab } from "./focus";
import { HiddenTexts } from "./HiddenTexts";
import { OutgoingView } from "./OutgoingView";
import { OwnText, UnusedText } from "./OwnText";
import { PublishPanel } from "./PublishPanel";
import { isDueByHand, isLive, isOpen, needsAttention, type Progress } from "./progress";
import { SettingsForm } from "./settings/SettingsForm";
import { formatTime, useNow } from "./time";
import { noteChoice, type Seen, useSeen } from "./useSeen";
import { useWhen } from "./useWhen";

const NO_POST: Post = { segments: [], copies: [], deleted_at: null, ...NO_CHANNELS };

/** A post from its first word to what became of it on every channel. */
export function PostEditor(props: {
  id: string;
  row: Row<"post"> | null;
  /** Those of the post. */
  files: MediaById;
  progress: Progress[];
  channels: Channels;
  groups: KnownGroup[];
  /** Where the posts before this one went, the last one first. */
  lastPosts: string[][];
  /** Whether `channels` has all that the server knows. */
  isComplete: boolean;
  /** The time for which the user has started this draft. */
  planned?: number;
}) {
  const { id, row, files, progress, channels, groups, lastPosts, isComplete, planned } = props;
  const post = useMemo(() => view(row) ?? NO_POST, [row]);
  // The server may not know yet that the post is on its way, and send an alt text of the AI.
  const media = useMemo(
    () =>
      withoutNewsOfAi(
        files,
        progress.filter(isOpen).map(({ content }) => content),
      ),
    [files, progress],
  );
  const { rules, error } = usePostRules();
  const live = progress.filter(isLive);
  const shown = progress.filter((one) => isLive(one) || needsAttention(one, post));
  const now = useNow();
  // Where the user has to publish it by hand now, its text is next to the button that copies it.
  const others = shown.filter((one) => !isDueByHand(one, channelOf(channels, one.channel), now));
  const selected = post.channels.map((channel) => channelOf(channels, channel));
  const free = selected.filter(({ id }) => !live.some(({ channel }) => channel === id));
  // While something is on its way, the post stays as it is. Otherwise nobody could tell what goes out.
  const isLocked = progress.some(isOpen);
  const isDone = live.length > 0 && free.length === 0;
  const canEdit = !isLocked && !isDone;
  // These live as long as the page, also while there is nothing to edit.
  const seen = useRef<Seen>(new Map());
  const plan = useWhen(progress, planned);
  return (
    <>
      {post.origin && canEdit && (
        <p className="warning">
          <strong>{post.origin}</strong> worked on this draft. Read it before you publish it.
        </p>
      )}
      <DeliveryPanel {...{ id, post, progress, channels, media, rules, now }} />
      {!isLocked && (
        <ChannelPicker
          {...{ id, post, channels, groups, lastPosts, isComplete, progress, rules }}
          onChoose={(channel, start, from) =>
            noteChoice(seen.current, { post, media, rules }, channel, start, from)
          }
        />
      )}
      {!canEdit && <OutgoingView {...{ progress: others, channels }} />}
      <HiddenTexts
        {...{ post, progress: shown, channels, media, rules, tabs: canEdit ? free : null }}
      />
      {canEdit && (
        <Editor
          {...{ id, row, post, media, rules, channels: free, seen: seen.current, plan }}
          published={live.map(({ channel }) => channelOf(channels, channel))}
          all={channels}
        />
      )}
      {error && <RulesError error={error} />}
    </>
  );
}

interface EditorProps {
  id: string;
  row: Row<"post"> | null;
  post: Post;
  /** Those that can still get the post. */
  channels: NamedChannel[];
  /** Those that have it already. */
  published: NamedChannel[];
  /** Also those that the post does not go to. */
  all: Channels;
  media: MediaById;
  rules?: PostRules;
  seen: Seen;
  plan: ReturnType<typeof useWhen>;
}

function Editor(props: EditorProps) {
  const { id, row, post, channels, published, all, media, rules, seen, plan } = props;
  const [open, setOpen] = useState<{ tab: string | null; isNews: boolean }>({
    tab: null,
    isNews: false,
  });
  const tab = channels.some(({ id }) => id === open.tab) ? open.tab : null;
  const targets = useMemo(
    () => (rules ? channels.map((channel) => targetFor(rules, channel, post, media)) : []),
    [rules, channels, post, media],
  );
  const target = targets.find(({ channel }) => channel.id === tab);
  // The shared text has to fit the channels that use it.
  const measured = target ? [target] : targets.filter(({ isOwn }) => !isOwn);
  const place = { post, version: row?.version ?? 0, postId: id };
  const { findUnseen, leave } = useSeen(seen, {
    id,
    post,
    isThere: row !== null,
    version: row?.version ?? 0,
    media,
    rules,
    channels,
    tab,
  });

  function show(tab: string | null, isNews = false) {
    leave();
    flushSync(() => setOpen({ tab, isNews }));
  }

  function hasText(tab: string | null, text: string) {
    const isThere = tab === null || channels.some(({ id }) => id === tab);
    return isThere && threadOf(id, post, tab).some(({ id }) => id === text);
  }

  function goTo({ problem, tab }: Finding) {
    show(tab);
    focusOn(problem, threadOf(id, post, tab));
  }

  function showUnseen() {
    const unseen = findUnseen();
    if (unseen) {
      show(unseen, true);
      focusOnTab();
    }
    return unseen !== undefined;
  }

  return (
    <>
      {channels.length > 0 && (
        <ChannelTabs
          channels={channels}
          targets={targets}
          selected={tab}
          onSelect={(tab) => show(tab)}
        />
      )}
      <div className="composer" {...(channels.length > 0 && panelProps(tab))}>
        {target && open.isNews && (
          <p role="alert" className="warning">
            {post.origin
              ? "You have not looked at this version yet."
              : "This was changed since you last looked at it, for example on another device or by the AI."}{" "}
            Check it, and then publish.
          </p>
        )}
        {target && <OwnText id={id} post={post} target={target} />}
        {/* There are no targets while the rules load. */}
        {targets.length > 0 && measured.length === 0 && <UnusedText {...{ targets, published }} />}
        <AiWork tab={tab} hasText={hasText}>
          <Composer
            key={tab}
            id={id}
            row={row}
            channel={tab}
            measure={rules && ((segments) => measure(rules, measured, media, segments))}
            takesThreads={measured.every(({ takesThreads }) => takesThreads)}
          />
        </AiWork>
        {rules && (
          <PeopleInText
            rules={rules}
            segments={threadOf(id, post, tab)}
            channels={measured.map(({ channel }) => channel)}
          />
        )}
        {target && rules && (
          <SettingsForm
            {...{ rules, media }}
            key={`settings ${tab}`}
            channel={target.channel}
            outgoing={target.outgoing}
            place={{ ...place, channelId: target.channel.id }}
          />
        )}
      </div>
      {channels.length === 0 && (
        <NoChannel plan={plan} canPublish={rules !== undefined && hasAccount(all)} />
      )}
      {rules && targets.length > 0 && (
        <PublishPanel
          {...{ id, rules, media, post, targets, all, published, plan }}
          findings={findingsOf(targets)}
          onGoTo={goTo}
          showUnseen={showUnseen}
        />
      )}
    </>
  );
}

/** In the place of the panel that publishes a draft and shows its time. It only comes with the first channel. */
function NoChannel(props: {
  plan: ReturnType<typeof useWhen>;
  /** Whether a channel is all that is missing. */
  canPublish: boolean;
}) {
  const { plan, canPublish } = props;
  // The time can pass while the page is open, and the time zone can change.
  const now = useNow();
  const time = plan.due ?? new Date(plan.time).getTime() / 1000;
  if (plan.choice === "later" && time > now) {
    return <p className="muted">Choose a channel to schedule this for {formatTime(time)}.</p>;
  }
  return canPublish ? <p className="muted">Choose a channel to publish this.</p> : null;
}

function RulesError({ error }: { error: string }) {
  async function retry(button: Element) {
    await loadRules();
    // The button stays if that did not work, and the user can be writing by now.
    if (!button.isConnected && document.activeElement === document.body) {
      focusOnHeading();
    }
  }

  return (
    <section className="panel failure" role="alert">
      <p>
        Piggy could not load what it knows about the platforms. You can write, but not count
        characters, change settings or publish. ({error})
      </p>
      <button
        type="button"
        className="button secondary"
        onClick={({ currentTarget }) => retry(currentTarget)}
      >
        Try again
      </button>
    </section>
  );
}
