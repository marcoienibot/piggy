import { type ComponentProps, useImperativeHandle, useLayoutEffect, useRef, useState } from "react";

interface Props extends Omit<ComponentProps<"textarea">, "value" | "defaultValue" | "onChange"> {
  value: string;
  onChange: (value: string) => void;
}

/** A text field that is as high as its text, so that the page scrolls and not the field. */
export function GrowingTextarea({ value, onChange, ref, ...props }: Props) {
  const field = useRef<HTMLTextAreaElement>(null);
  const [initialValue] = useState(value);
  useImperativeHandle(ref, () => field.current as HTMLTextAreaElement, []);

  // React would put the cursor at the end when the text changes on another device.
  useLayoutEffect(() => {
    const node = field.current;
    if (!node || node.value === value) {
      return;
    }
    const { value: before, selectionStart, selectionEnd } = node;
    node.value = value;
    if (document.activeElement === node) {
      node.setSelectionRange(
        movedCursor(before, value, selectionStart),
        movedCursor(before, value, selectionEnd),
      );
    }
  }, [value]);

  return (
    // The copy of the text in the style sheet gives the wrapper its height.
    <div className="growing" data-text={value}>
      <textarea
        {...props}
        ref={field}
        rows={1}
        defaultValue={initialValue}
        onChange={(event) => onChange(event.currentTarget.value)}
      />
    </div>
  );
}

/** Where the cursor belongs after the text around it changed. */
export function movedCursor(before: string, after: string, cursor: number) {
  const shorter = Math.min(before.length, after.length);
  let start = 0;
  while (start < shorter && before[start] === after[start]) {
    start++;
  }
  let end = 0;
  while (end < shorter - start && before.at(-1 - end) === after.at(-1 - end)) {
    end++;
  }
  if (cursor <= start) {
    return cursor;
  }
  if (cursor >= before.length - end) {
    return cursor + after.length - before.length;
  }
  return after.length - end;
}
