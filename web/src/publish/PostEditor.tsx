import { useMemo, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { type Channels, channelOf, type NamedChannel } from "../channels/useChannels";
import { Composer } from "../drafts/Composer";
import { threadOf } from "../drafts/thread";
import { loadRules, type Rules, useRules } from "../rules/useRules";
import { isByAi, NO_CHANNELS, type Post, type Row, view } from "../sync/db";
import { mediaOf } from "../sync/segments";
import { ChannelPicker } from "./ChannelPicker";
import { ChannelTabs, panelProps } from "./ChannelTabs";
import { type Finding, findingsOf, measure, type Target, targetFor } from "./check";
import { type MediaById, withoutNewsOfAi } from "./content";
import { DeliveryPanel } from "./DeliveryPanel";
import { focusOn, focusOnTab } from "./focus";
import { HiddenTexts } from "./HiddenTexts";
import { OutgoingView } from "./OutgoingView";
import { OwnText } from "./OwnText";
import { PublishPanel } from "./PublishPanel";
import { isLive, isOpen, needsAttention, type Progress } from "./progress";
import { SettingsForm } from "./settings/SettingsForm";
import { useMediaOf } from "./usePublishing";
import { type Seen, useSeen } from "./useSeen";

const NO_POST: Post = { segments: [], copies: [], deleted_at: null, ...NO_CHANNELS };

/** A post from its first word to what became of it on every channel. */
export function PostEditor(props: {
  id: string;
  row: Row<"post"> | null;
  progress: Progress[];
  channels: Channels;
}) {
  const { id, row, progress, channels } = props;
  const post = useMemo(() => view(row) ?? NO_POST, [row]);
  const files = useMediaOf(post);
  // The server may not know yet that the post is on its way, and send an alt text of the AI.
  const media = useMemo(
    () =>
      withoutNewsOfAi(
        files,
        progress.filter(isOpen).map(({ content }) => content),
      ),
    [files, progress],
  );
  const { rules, error } = useRules();
  const live = progress.filter(isLive);
  const shown = progress.filter((one) => isLive(one) || needsAttention(one, post));
  const selected = post.channels.map((channel) => channelOf(channels, channel));
  const free = selected.filter(({ id }) => !live.some(({ channel }) => channel === id));
  // While something is on its way, the post stays as it is. Otherwise nobody could tell what goes out.
  const isLocked = progress.some(isOpen);
  const isDone = live.length > 0 && free.length === 0;
  const canEdit = !isLocked && !isDone;
  // It lives as long as the page, also while there is nothing to edit.
  const seen = useRef<Seen>(new Map());
  return (
    <>
      <DeliveryPanel {...{ id, post, progress, channels, media, rules }} />
      {!isLocked && <ChannelPicker {...{ id, post, channels, progress, rules }} />}
      {!canEdit && <OutgoingView {...{ progress: shown, channels }} />}
      <HiddenTexts
        {...{ post, progress: shown, channels, media, rules, tabs: canEdit ? free : null }}
      />
      {canEdit && (
        <Editor
          {...{ id, row, post, media, rules, channels: free, seen: seen.current }}
          published={live.map(({ channel }) => channelOf(channels, channel))}
        />
      )}
      {error && <RulesError error={error} />}
    </>
  );
}

function isAnyByAi({ outgoing }: Target, media: MediaById) {
  const images = mediaOf(outgoing.segments).map((id) => media.get(id));
  return images.some((image) => image && isByAi(image));
}

interface EditorProps {
  id: string;
  row: Row<"post"> | null;
  post: Post;
  /** Those that can still get the post. */
  channels: NamedChannel[];
  /** Those that have it already. */
  published: NamedChannel[];
  media: MediaById;
  rules?: Rules;
  seen: Seen;
}

function Editor({ id, row, post, channels, published, media, rules, seen }: EditorProps) {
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
    seq: row?.seq ?? 0,
    media,
    rules,
    channels,
    tab,
  });

  function show(tab: string | null, isNews = false) {
    leave();
    flushSync(() => setOpen({ tab, isNews }));
  }

  function goTo({ problem, tab }: Finding) {
    show(tab);
    focusOn(problem, threadOf(post, tab));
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
            This was changed since you last looked at it, for example{" "}
            {isAnyByAi(target, media) ? "because the AI described an image" : "on another device"}.
            Check it, and then publish.
          </p>
        )}
        {target && <OwnText id={id} post={post} target={target} />}
        <Composer
          key={tab}
          id={id}
          row={row}
          channel={tab}
          measure={rules && ((segments) => measure(rules, measured, media, segments))}
        />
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
      {rules && targets.length > 0 && (
        <PublishPanel
          {...{ id, rules, media, post, targets, published }}
          findings={findingsOf(targets)}
          onGoTo={goTo}
          showUnseen={showUnseen}
        />
      )}
    </>
  );
}

function RulesError({ error }: { error: string }) {
  return (
    <section className="panel failure" role="alert">
      <p>
        Piggy could not load what it knows about the platforms. You can write, but not count
        characters, change settings or publish. ({error})
      </p>
      <button type="button" className="button secondary" onClick={loadRules}>
        Try again
      </button>
    </section>
  );
}
