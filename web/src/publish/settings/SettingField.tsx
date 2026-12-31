import { type ReactNode, useId, useState } from "react";
import type { NamedChannel } from "../../channels/useChannels";
import { GrowingTextarea } from "../../drafts/GrowingTextarea";
import { isEqual } from "../../sync/segments";
import { toLocalInput } from "../time";
import { ChoiceFromTool, ChoicesFromTool } from "./Choices";
import type { Field, Kind } from "./fields";
import { Select } from "./Select";
import { type Place, useSetting } from "./useSetting";

interface Props {
  field: Field;
  channel: NamedChannel;
  place: Place;
}

/** A label with the control that fits the kind of setting. */
export function SettingField({ field, channel, place }: Props) {
  const { value, change } = useSetting(place, field.path);
  const id = useId();
  const isFlag = field.kind === "flag";
  const label = (
    <label htmlFor={id}>
      {field.label}
      {!field.required && !isFlag && <span className="muted"> (optional)</span>}
    </label>
  );
  return (
    <div className={isFlag ? "field check" : "field"} data-setting={field.path}>
      {isFlag ? (
        <>
          <input
            id={id}
            type="checkbox"
            checked={value === true}
            onChange={({ currentTarget }) => change(currentTarget.checked || null)}
          />
          {label}
        </>
      ) : (
        <>
          {label}
          <Control id={id} value={value} change={change} {...{ field, channel, place }} />
        </>
      )}
      {field.help && <p className="muted">{field.help}</p>}
    </div>
  );
}

export interface ControlProps extends Props {
  id: string;
  value: unknown;
  change: (value: unknown) => void;
}

function Control(props: ControlProps): ReactNode {
  const { id, value, change, field, channel } = props;
  const text = value === undefined || value === null ? "" : String(value);
  switch (field.kind) {
    case "long":
      return <GrowingTextarea id={id} value={text} onChange={(text) => change(text || null)} />;
    case "text":
    case "url":
    case "date":
    case "time":
      return (
        <input
          id={id}
          type={isReadable(field.kind, text) ? field.kind : "text"}
          dir="auto"
          value={text}
          onChange={({ currentTarget }) => change(currentTarget.value || null)}
        />
      );
    case "number":
      return (
        <input
          id={id}
          type="number"
          value={text}
          onChange={({ currentTarget }) =>
            change(currentTarget.value ? currentTarget.valueAsNumber : null)
          }
        />
      );
    case "moment":
      if (!isReadable(field.kind, text)) {
        return (
          <input
            id={id}
            type="text"
            value={text}
            onChange={({ currentTarget }) => change(currentTarget.value || null)}
          />
        );
      }
      return (
        <input
          id={id}
          type="datetime-local"
          value={text && toLocalInput(new Date(text))}
          onChange={({ currentTarget }) =>
            change(currentTarget.value ? new Date(currentTarget.value).toISOString() : null)
          }
        />
      );
    case "yes-no":
      return (
        <Select
          id={id}
          value={text}
          required={field.required}
          options={[
            { value: "true", label: "Yes" },
            { value: "false", label: "No" },
          ]}
          onChange={(value) => change(value === null ? null : value === "true")}
        />
      );
    case "choice":
      return (
        <Select
          id={id}
          value={text}
          required={field.required}
          options={field.options ?? []}
          onChange={change}
        />
      );
    case "words":
      return (
        <Words
          {...{ id, value, change }}
          isTags={field.path === "tags" && channel.service !== "direct"}
        />
      );
    case "lookup":
      return <ChoiceFromTool {...props} />;
    case "tags":
      return <ChoicesFromTool {...props} />;
    case "flag":
    case "communities":
      return null;
  }
}

/** Not the 30th of February, which `Date` takes for the 2nd of March. */
function isDay(text: string) {
  const date = new Date(`${text}T00:00Z`);
  return !Number.isNaN(date.getTime()) && date.toISOString().slice(0, 10) === text;
}

/** Browsers show an empty field for a date or a time that they do not understand. */
function isReadable(kind: Kind, text: string) {
  switch (kind) {
    case "date":
      return !text || isDay(text);
    case "time":
      return !text || /^([01]\d|2[0-3]):[0-5]\d$/.test(text);
    case "moment":
      return !text || !Number.isNaN(Date.parse(text));
    default:
      return true;
  }
}

function Words(props: {
  id: string;
  value: unknown;
  change: (value: unknown) => void;
  /** Postiz has an object for each tag. */
  isTags: boolean;
}) {
  const words = Array.isArray(props.value) ? props.value.map((item) => item?.label ?? item) : [];
  // What the user types is not always a list yet, for example right after a comma. It is shown as long
  // as no other device has other words.
  const [typed, setTyped] = useState("");
  const isTyped = isEqual(wordsIn(typed), words);

  function change(text: string) {
    setTyped(text);
    const words = wordsIn(text);
    const items = props.isTags ? words.map((word) => ({ value: word, label: word })) : words;
    props.change(items.length > 0 ? items : null);
  }

  return (
    <input
      id={props.id}
      type="text"
      value={isTyped ? typed : words.join(", ")}
      placeholder="Separate them with commas"
      autoCapitalize="none"
      onChange={({ currentTarget }) => change(currentTarget.value)}
    />
  );
}

function wordsIn(text: string) {
  const words = text.split(",").map((word) => word.trim());
  return words.filter(Boolean);
}
