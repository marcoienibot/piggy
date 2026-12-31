import {
  type ClipboardEvent,
  type ComponentProps,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { changeField, isChanging } from "./changeField";

interface Props extends Omit<ComponentProps<"textarea">, "value" | "defaultValue" | "onChange"> {
  value: string;
  onChange: (value: string) => void;
  /** The text is marked from here on, because it is too long. */
  overflowAt?: number;
}

/** A text field that is as high as its text, so that the page scrolls and not the field. */
export function GrowingTextarea({ value, onChange, overflowAt, ref, onPaste, ...props }: Props) {
  const field = useRef<HTMLTextAreaElement>(null);
  const [initial, setInitial] = useState({ value, key: 0 });
  // biome-ignore lint/correctness/useExhaustiveDependencies: with a new key comes a new field
  useImperativeHandle(ref, () => field.current as HTMLTextAreaElement, [initial.key]);

  const { maxLength = Number.POSITIVE_INFINITY } = props;
  const [isCut, setIsCut] = useState(false);

  function paste(event: ClipboardEvent<HTMLTextAreaElement>) {
    onPaste?.(event);
    if (event.defaultPrevented) {
      return;
    }
    const { selectionStart, selectionEnd, value } = event.currentTarget;
    const pasted = event.clipboardData.getData("text/plain").replaceAll("\r\n", "\n");
    const kept = value.length - (selectionEnd - selectionStart);
    setIsCut(kept + pasted.length > maxLength);
  }

  // React would put the cursor at the end when the text changes on another device.
  useLayoutEffect(() => {
    const node = field.current;
    // The field can have half an emoji. Another text would confuse the undo of the browser.
    if (!node || node.value.toWellFormed() === value.toWellFormed()) {
      return;
    }
    if (document.activeElement === node) {
      changeField(node, value);
    } else {
      // The browser would put what it undoes at places that are not the same any more. A new field has
      // nothing to undo.
      setInitial(({ key }) => ({ value, key: key + 1 }));
    }
  }, [value]);

  return (
    // The copy of the text in the style sheet gives the wrapper its height.
    <>
      <div className="growing" data-text={value}>
        {overflowAt !== undefined && (
          // Lies behind the text of the field, which cannot have marks itself.
          <div className="overflow" aria-hidden="true" dir="auto">
            {value.slice(0, overflowAt)}
            <mark>{value.slice(overflowAt)}</mark>{" "}
          </div>
        )}
        <textarea
          {...props}
          key={initial.key}
          ref={field}
          rows={1}
          dir="auto"
          onPaste={paste}
          defaultValue={initial.value}
          onChange={(event) => {
            const { value } = event.currentTarget;
            if (value.length < maxLength - 1) {
              setIsCut(false);
            }
            if (!isChanging(event.currentTarget)) {
              // Some keyboards send an emoji in two halves, so the first one has to stay in the field.
              onChange(value.toWellFormed());
            }
          }}
        />
      </div>
      <p role="alert" className="error">
        {/* The browser leaves it out without a word. It does not cut an emoji into halves. */}
        {isCut &&
          value.length >= maxLength - 1 &&
          `The end of what you pasted is missing: there is room for ${maxLength.toLocaleString("en")} characters.`}
      </p>
    </>
  );
}
