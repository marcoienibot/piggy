import { useLayoutEffect, useRef } from "react";
import type { KnownGroup } from "../groups/groups";
import { bringIntoView } from "./bringIntoView";

/**
 * Chooses which accounts are shown. These are buttons, because the arrow keys would open every group on the way to
 * another one, and the post would lose the accounts that one of them does not have.
 */
export function GroupSwitch(props: {
  groups: KnownGroup[];
  /** `undefined`: all accounts. */
  open?: KnownGroup;
  /** Whether the post can move already. */
  isReady: boolean;
  onOpen: (group?: KnownGroup) => void;
}) {
  const { groups, open, isReady, onOpen } = props;
  const list = useRef<HTMLDivElement>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: only another group is a reason to move them
  useLayoutEffect(() => bringIntoView(list.current), [open?.id]);
  return (
    // biome-ignore lint/a11y/useSemanticElements: it is a part of the channels, and not a form of its own
    <div ref={list} role="group" aria-label="Switch the post to another group" className="tabs">
      {[...groups, undefined].map((group) => (
        <button
          key={group?.id ?? "all"}
          type="button"
          className="tab"
          aria-pressed={group?.id === open?.id}
          disabled={!isReady}
          onClick={() => onOpen(group)}
        >
          {group?.name ?? "All accounts"}
        </button>
      ))}
    </div>
  );
}
