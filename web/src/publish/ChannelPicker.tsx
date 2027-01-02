import { type MouseEvent, useState } from "react";
import { Link, useLocation } from "react-router";
import { PlatformMark } from "../channels/ChannelName";
import { type Channels, channelOf, listed, type NamedChannel } from "../channels/useChannels";
import { showFocused } from "../keyboard";
import { NotLoaded } from "../NotLoaded";
import type { Rules } from "../rules/useRules";
import { db, type Post, type Settings } from "../sync/db";
import { addChannels, inOrder, removeChannel } from "../sync/mutations";
import { useAction } from "../useAction";
import { focusAround } from "./focus";
import { isLive, type Progress } from "./progress";
import { initialSettings } from "./settings/fields";

/** Where the post should go. */
export function ChannelPicker(props: {
  id: string;
  post: Post;
  channels: Channels;
  /** Where the post before this one went. */
  lastChannels: string[];
  /** Before this browser has everything, there can be channels that it does not know yet. */
  isComplete: boolean;
  progress: Progress[];
  rules?: Rules;
  /** Gets the settings that the channel starts with, or `null` if the user took it out. */
  onChoose: (channel: NamedChannel, start: Settings | null) => void;
}) {
  const { id, post, channels, lastChannels, isComplete, progress, rules } = props;
  const { busy, error, run, clearError } = useAction();
  const { pathname, search } = useLocation();
  const [news, setNews] = useState("");
  // The user can be about to press the button, so nothing is added to it any more, also not what comes back.
  const [offered, setOffered] = useState(lastChannels);
  const left = offered.filter((channel) => channels.get(channel)?.state === "ready");
  if (left.length < offered.length) {
    setOffered(left);
  }
  const known = [...channels.values()].filter(({ state }) => state !== "gone");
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
  const names = listed(again.map((channel) => nameAmong(known, channel)));

  function choose(chosen: NamedChannel[]) {
    const starts = chosen.map((channel): [string, Settings] => {
      const settings = initialSettings(rules, channel);
      props.onChoose(channel, settings);
      return [channel.id, settings];
    });
    return inOrder(() => addChannels(db, id, starts));
  }

  function takeOut(channel: NamedChannel) {
    props.onChoose(channel, null);
    return inOrder(() => removeChannel(db, id, channel.id));
  }

  function toggle(channel: NamedChannel, isSelected: boolean) {
    setNews("");
    clearError();
    (isSelected ? choose([channel]) : takeOut(channel)).catch(console.error);
  }

  function chooseAgain({ currentTarget }: MouseEvent) {
    focusAround(currentTarget);
    run(async () => {
      await choose(again);
      setNews(`Chosen: ${names}`);
    });
  }

  return (
    <fieldset onFocus={showFocused} tabIndex={-1}>
      <legend>Channels</legend>
      <div className="picker">
        {all.map((channel) => {
          const isDone = progress.some((one) => one.channel === channel.id && isLive(one));
          return (
            <label key={channel.id} className="chip">
              <input
                type="checkbox"
                checked={isDone || post.channels.includes(channel.id)}
                disabled={isDone}
                onChange={({ currentTarget }) => toggle(channel, currentTarget.checked)}
              />
              <PlatformMark network={channel.network} name={channel.platformName} />
              <span>
                {channel.platformName} <span className="muted">{channel.account}</span>
              </span>
            </label>
          );
        })}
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
    </fieldset>
  );
}

/** With the account only if there are several on the same network. */
function nameAmong(channels: NamedChannel[], { platformName, label }: NamedChannel) {
  const isOnly = channels.filter((other) => other.platformName === platformName).length === 1;
  return isOnly ? platformName : label;
}
