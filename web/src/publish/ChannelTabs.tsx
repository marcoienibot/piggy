import { type KeyboardEvent, type MouseEvent, useLayoutEffect, useRef } from "react";
import type { NamedChannel } from "../channels/useChannels";
import { hasModifier } from "../keyboard";
import { roomLeft, type Target } from "./check";

const PANEL = "channel-panel";
const tabId = (channel: string | null) => `channel-tab-${channel ?? "all"}`;

/** For the element that shows the open tab. */
export function panelProps(tab: string | null) {
  return { id: PANEL, role: "tabpanel", "aria-labelledby": tabId(tab) };
}

/** The shared text, and one tab for every channel. `null` is the shared text. */
export function ChannelTabs(props: {
  channels: NamedChannel[];
  targets: Target[];
  selected: string | null;
  onSelect: (channel: string | null) => void;
}) {
  const { channels, targets, selected, onSelect } = props;
  const list = useRef<HTMLDivElement>(null);
  const tabs = [null, ...channels.map(({ id }) => id)];
  const platforms = channels.map(({ platformName }) => platformName);

  // biome-ignore lint/correctness/useExhaustiveDependencies: only another tab is a reason to move them
  useLayoutEffect(() => {
    if (list.current) {
      bringIntoView(list.current);
    }
  }, [selected]);

  function move(event: KeyboardEvent) {
    const place = tabs.indexOf(selected);
    const to = { ArrowRight: place + 1, ArrowLeft: place - 1, Home: 0, End: -1 }[event.key];
    // With Alt, for example, an arrow key goes back to the last page.
    if (to !== undefined && !hasModifier(event)) {
      event.preventDefault();
      const next = tabs.at(to % tabs.length) ?? null;
      onSelect(next);
      list.current?.querySelector<HTMLElement>(`#${tabId(next)}`)?.focus();
    }
  }

  const propsOf = (tab: string | null) => ({
    id: tabId(tab),
    role: "tab",
    type: "button" as const,
    className: "tab",
    "aria-selected": tab === selected,
    "aria-controls": PANEL,
    tabIndex: tab === selected ? 0 : -1,
    // The tabs come to where "Same as last time" was, so the second click of a double click on that arrives here.
    onClick: ({ detail }: MouseEvent) => detail < 2 && onSelect(tab),
  });

  return (
    <div ref={list} role="tablist" aria-label="Text for" className="tabs" onKeyDown={move}>
      <button {...propsOf(null)}>
        All
        <span className="tab-hint muted">Shared text</span>
      </button>
      {channels.map(({ id, platformName, account, label }) => (
        <button key={id} {...propsOf(id)}>
          {platforms.indexOf(platformName) === platforms.lastIndexOf(platformName)
            ? platformName
            : label}
          <Hint target={targets.find(({ channel }) => channel.id === id)} account={account} />
        </button>
      ))}
    </div>
  );
}

/** Shows the open tab, which a problem can have opened. `scrollIntoView` would move the whole page too. */
function bringIntoView(list: HTMLElement) {
  const tab = list.querySelector('[aria-selected="true"]')?.getBoundingClientRect();
  const { left, right } = list.getBoundingClientRect();
  if (tab) {
    list.scrollLeft += Math.min(tab.left - left, 0) + Math.max(tab.right - right, 0);
  }
}

function Hint({ target, account }: { target?: Target; account: string }) {
  const room = target && roomLeft(target);
  const errors = target?.problems.filter(({ severity }) => severity === "error").length ?? 0;
  let text = target?.isOwn ? "" : account;
  if (room !== undefined && room < 0) {
    text = `${(-room).toLocaleString("en")} too many`;
  } else if (errors > 0) {
    text = `${errors} to fix`;
  } else if (room !== undefined) {
    text = `${room.toLocaleString("en")} left`;
  }
  return (
    <span className={errors > 0 ? "tab-hint error" : "tab-hint muted"}>
      {[target?.isOwn && "Own text", text].filter(Boolean).join(" · ")}
    </span>
  );
}
