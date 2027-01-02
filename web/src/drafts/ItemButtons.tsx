import type { ReactNode } from "react";
import { IconButton } from "../IconButton";
import { ICONS } from "../icons";

/** Moves a post or an image among the others, and removes it. */
export function ItemButtons(props: {
  /** Such as "image 2". */
  name: string;
  index: number;
  count: number;
  onMove: (by: -1 | 1) => void;
  onRemove: () => void;
  /** Another button, which only some of them have. At the start, so that the others stay below each other. */
  children?: ReactNode;
}) {
  const { name, index, count, onMove, onRemove, children } = props;
  return (
    <div className="item-buttons">
      {children}
      {count > 1 && (
        <>
          <IconButton
            icon={ICONS.up}
            label={`Move ${name} up`}
            disabled={index === 0}
            onClick={() => onMove(-1)}
          />
          <IconButton
            icon={ICONS.down}
            label={`Move ${name} down`}
            disabled={index === count - 1}
            onClick={() => onMove(1)}
          />
        </>
      )}
      <IconButton icon={ICONS.remove} label={`Remove ${name}`} onClick={onRemove} />
    </div>
  );
}
