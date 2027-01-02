import { type MouseEvent, useRef, useState } from "react";
import { Link, useLocation } from "react-router";
import { ChannelChip } from "../channels/ChannelChip";
import {
  type Channels,
  channelOf,
  connected,
  listed,
  type NamedChannel,
  nameAmong,
} from "../channels/useChannels";
import type { KnownGroup } from "../groups/groups";
import { showFocused } from "../keyboard";
import { NotLoaded } from "../NotLoaded";
import type { Rules } from "../rules/useRules";
import { type Choices, db, type Post, type Settings } from "../sync/db";
import { addChannels, changeChannels, inOrder, removeChannel } from "../sync/mutations";
import { useAction } from "../useAction";
import { focusAround } from "./focus";
import { GroupSwitch } from "./GroupSwitch";
import { type Move, moveTo } from "./moveTo";
import { groupFor, rememberGroup } from "./openGroup";
import { isLive, type Progress } from "./progress";
import { initialSettings } from "./settings/fields";
import { loadProgress } from "./usePublishing";

/** Where the post should go. */
export function ChannelPicker(props: {
  id: string;
  post: Post;
  channels: Channels;
  groups: KnownGroup[];
  /** Where the posts before this one went, the last one first. */
  lastPosts: string[][];
  /** Before this browser has everything, there can be channels that it does not know yet. */
  isComplete: boolean;
  progress: Progress[];
  rules?: Rules;
  /**
   * Gets the settings that the channel starts with, or `null` if the user took it out. `from` is the one that it takes over
   * other settings from.
   */
  onChoose: (channel: NamedChannel, start: Settings | null, from?: NamedChannel) => void;
}) {
  const { id, post, channels, lastPosts, isComplete, progress, rules } = props;
  const { busy, error, run, clearError } = useAction();
  const { pathname, search } = useLocation();
  const [news, setNews] = useState("");
  /** The last switch to another group that changed the post. */
  const [lastMove, setLastMove] = useState<Move>();
  const known = connected(channels);
  // One without an account would be an empty page.
  const groups = props.groups.filter((group) =>
    known.some(({ id }) => group.channels.includes(id)),
  );
  const usual = groupFor(post, groups);
  // Before that, an account that is still missing would look as if the group had none.
  const isReady = isComplete && rules !== undefined;
  // `null`: all accounts. Once everything is here, only the user opens another one, so that no channel goes away while
  // they choose.
  const [chosenId, setChosenId] = useState<string | null>();
  const open = chosenId === undefined ? usual : groups.find(({ id }) => id === chosenId);
  if (isReady && chosenId === undefined) {
    setChosenId(usual?.id ?? null);
  }
  const picker = useRef<HTMLDivElement>(null);
  /** What the user pressed stays in its place, also if it is of another group and not chosen any more. */
  const [kept, setKept] = useState<string[]>([]);
  // The user can be about to press the button, so nothing is added to it any more, also not what comes back.
  const [offered, setOffered] = useState(() => lastIn(lastPosts, open));
  const left = offered.filter(
    (channel) => channels.get(channel)?.state === "ready" && isIn(open, channel),
  );
  if (left.length < offered.length) {
    setOffered(left);
  }
  const others = post.channels.filter((channel) => !known.some(({ id }) => id === channel));
  const all = [...known, ...others.map((channel) => channelOf(channels, channel))];
  if (all.length === 0) {
    return isComplete ? (
      <p className="muted">
        To publish this, add an account in the{" "}
        <Link to="/settings" state={{ draft: pathname + search }}>
          settings
        </Link>
        .
      </p>
    ) : (
      <NotLoaded />
    );
  }

  const isUntouched = post.channels.length === 0 && !progress.some(isLive);
  const again = isUntouched ? known.filter(({ id }) => left.includes(id)) : [];
  const isDone = (channel: string) => hasPost(progress, channel);
  // Whatever gets the post has to be in sight, also if it is not in the group.
  const shown = all.filter(
    ({ id }) => isIn(open, id) || post.channels.includes(id) || isDone(id) || kept.includes(id),
  );
  const names = listed(again.map((channel) => nameAmong(shown, channel)));

  function start(channel: NamedChannel, from?: NamedChannel): [string, Settings] {
    const settings = initialSettings(rules, channel);
    props.onChoose(channel, settings, from);
    return [channel.id, settings];
  }

  function choose(chosen: NamedChannel[]) {
    const starts = chosen.map((channel) => start(channel));
    return inOrder(() => addChannels(db, id, starts));
  }

  function takeOut(channel: NamedChannel) {
    props.onChoose(channel, null);
    return inOrder(() => removeChannel(db, id, channel.id));
  }

  function toggle(channel: NamedChannel, isSelected: boolean) {
    setNews("");
    clearError();
    setChosenId(open?.id ?? null);
    setKept((kept) => [...kept, channel.id]);
    (isSelected ? choose([channel]) : takeOut(channel)).catch(console.error);
  }

  function openGroup(group?: KnownGroup) {
    setNews("");
    clearError();
    if (picker.current) {
      picker.current.scrollLeft = 0;
    }
    setKept([]);
    setChosenId(group?.id ?? null);
    setOffered(lastIn(lastPosts, group));
    rememberGroup(group);
    if (!group || !rules) {
      return;
    }
    let done: Move | undefined;
    const change = async (post: Post) => {
      const progress = await loadProgress(id);
      const isFixed = (channel: string) => hasPost(progress, channel);
      const move = moveTo(group, post, channels, isFixed, rules);
      for (const channel of move.remove) {
        props.onChoose(channel, null);
      }
      for (const { channel, from } of move.add) {
        start(channel, from);
      }
      done = move;
      return {
        add: move.add.map(({ channel, choices }): [string, Choices] => [channel.id, choices]),
        remove: move.remove.map(({ id }) => id),
      };
    };
    inOrder(() => changeChannels(db, id, change))
      .then(() => {
        // A second press on the same group changes nothing, and what was lost before still is.
        if (done && done.remove.length > 0) {
          setNews(newsOf(done));
          setLastMove(done);
        }
      })
      .catch(console.error);
  }

  function chooseAgain({ currentTarget }: MouseEvent) {
    focusAround(currentTarget);
    setChosenId(open?.id ?? null);
    run(async () => {
      await choose(again);
      setNews(`Chosen: ${names}`);
    });
  }

  const loss = lastMove && lossOf(lastMove, post.channels);
  return (
    <fieldset onFocus={showFocused} tabIndex={-1}>
      <legend>Channels</legend>
      {groups.length > 0 && <GroupSwitch {...{ groups, open, isReady }} onOpen={openGroup} />}
      <div ref={picker} className="picker">
        {shown.map((channel) => (
          <ChannelChip
            key={channel.id}
            channel={channel}
            checked={isDone(channel.id) || post.channels.includes(channel.id)}
            disabled={isDone(channel.id)}
            onChange={({ currentTarget }) => toggle(channel, currentTarget.checked)}
          />
        ))}
      </div>
      {/* Below the channels, because it goes away with the first one, and the next one has to stay where it is. */}
      {again.length > 1 && (
        <div className="actions">
          <button type="button" className="button secondary" aria-busy={busy} onClick={chooseAgain}>
            Same as last time: <span className="muted">{names}</span>
          </button>
        </div>
      )}
      <p role="alert" className="error">
        {error}
      </p>
      <p role="status" className="visually-hidden">
        {news}
      </p>
      <div role="status">{loss && <p className="warning">{loss}</p>}</div>
    </fieldset>
  );
}

function isIn(group: KnownGroup | undefined, channel: string) {
  return !group || group.channels.includes(channel);
}

/** The channels of a group that the last post has that went to any of them. */
function lastIn(posts: string[][], group?: KnownGroup) {
  const inGroup = posts.map((channels) => channels.filter((channel) => isIn(group, channel)));
  return inGroup.find((channels) => channels.length > 0) ?? [];
}

/** For screen readers, because everybody else sees the channels. */
function newsOf({ add, remove, alone }: Move) {
  const replaced = remove.filter((channel) => !alone.includes(channel));
  return [
    ...sentence(
      "Chosen: ",
      add.map(({ channel }) => channel),
    ),
    ...sentence("Taken out: ", replaced),
  ].join(" ");
}

/** What a switch could not take along, and the user did not choose or take out since then. */
function lossOf({ add, alone }: Move, chosen: string[]) {
  const isChosen = ({ id }: NamedChannel) => chosen.includes(id);
  const incomplete = add.filter(({ isIncomplete }) => isIncomplete).map(({ channel }) => channel);
  return [
    ...sentence(
      "Taken out without a replacement: ",
      alone.filter((one) => !isChosen(one)),
    ),
    ...sentence("Not all settings moved to ", incomplete.filter(isChosen), ", so check them."),
  ].join(" ");
}

/** Empty without a channel. */
function sentence(start: string, channels: NamedChannel[], end = ".") {
  const names = listed(channels.map(({ label }) => label));
  return names ? [`${start}${names}${end}`] : [];
}

function hasPost(progress: Progress[], channel: string) {
  return progress.some((one) => one.channel === channel && isLive(one));
}
