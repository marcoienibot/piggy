import type { ComponentProps } from "react";
import { Icon } from "./Icon";

interface Props extends ComponentProps<"button"> {
  /** Its path. */
  icon: string;
  /** What it does, for screen readers and for the tooltip. */
  label: string;
}

/** A button without words. Touch shows no tooltip, so it must be harmless, or have an undo. */
export function IconButton({ icon, label, ...props }: Props) {
  return (
    <button type="button" className="icon-button" aria-label={label} {...props}>
      <Icon path={icon} />
    </button>
  );
}
