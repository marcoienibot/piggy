import { type FormEvent, useEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { ChannelChip } from "../channels/ChannelChip";
import { listed, type NamedChannel, useChannels } from "../channels/useChannels";
import { IconButton } from "../IconButton";
import { ICONS } from "../icons";
import { useNotify } from "../Notice";
import { isSameName } from "../people/names";
import { db, type GroupChanges } from "../sync/db";
import { newId } from "../sync/ids";
import { deleteGroup, inOrder, saveGroup } from "../sync/mutations";
import { type KnownGroup, useGroups } from "./groups";

const NEW = "new";

/** The accounts that the user posts to together. */
export function Groups() {
  const groups = useGroups();
  const channels = [...(useChannels()?.values() ?? [])].filter(({ state }) => state !== "gone");
  /** The group as it was before the edit. */
  const [editing, setEditing] = useState<KnownGroup | typeof NEW>();
  const notify = useNotify();
  if (!groups || channels.length === 0) {
    return null;
  }

  function remove({ id, name, channels }: KnownGroup, index: number) {
    focusOnEdit((groups?.[index + 1] ?? groups?.[index - 1])?.id);
    inOrder(() => deleteGroup(db, id));
    notify({
      text: `Group “${name}” removed`,
      undo: () => inOrder(() => saveGroup(db, id, { name, add: channels, is_new: true })),
    });
  }

  function close() {
    flushSync(() => setEditing(undefined));
    focusOnEdit(editing === NEW ? NEW : editing?.id);
  }

  return (
    <section className="panel">
      <h2>Groups</h2>
      <p>
        A group keeps accounts together, such as your personal ones or those of a page. In a draft,
        you can switch between them.
      </p>
      <ul className="editable">
        {groups.map((group, index) => (
          <li key={group.id}>
            {editing !== NEW && editing?.id === group.id ? (
              <GroupForm {...{ groups, channels }} group={editing} onClose={close} />
            ) : (
              <>
                <div>
                  <strong dir="auto">{group.name}</strong>
                  <p className="muted">{summaryOf(group, channels)}</p>
                </div>
                <IconButton
                  icon={ICONS.edit}
                  id={`group-${group.id}`}
                  label={`Edit ${group.name}`}
                  onClick={() => setEditing(group)}
                />
                <IconButton
                  icon={ICONS.remove}
                  label={`Remove ${group.name}`}
                  onClick={() => remove(group, index)}
                />
              </>
            )}
          </li>
        ))}
      </ul>
      {editing === NEW ? (
        <GroupForm {...{ groups, channels }} onClose={close} />
      ) : (
        <button
          type="button"
          id={`group-${NEW}`}
          className="button secondary"
          onClick={() => setEditing(NEW)}
        >
          Add group
        </button>
      )}
    </section>
  );
}

/** Without an id, it is the button that adds a group. While a form is open, it is its first field. */
function focusOnEdit(id = NEW) {
  document.getElementById(`group-${id}`)?.focus();
}

function summaryOf(group: KnownGroup, channels: NamedChannel[]) {
  const shown = channels.filter(({ id }) => group.channels.includes(id));
  return listed(shown.map(({ label }) => label)) || "No account";
}

function GroupForm(props: {
  groups: KnownGroup[];
  channels: NamedChannel[];
  /** As it was when the form opened. */
  group?: KnownGroup;
  onClose: () => void;
}) {
  const { groups, channels, group, onClose } = props;
  // Only one for each form, because a second press can come before the first one is stored.
  const [id] = useState(() => group?.id ?? newId());
  const [name, setName] = useState(group?.name ?? "");
  const [chosen, setChosen] = useState(group?.channels ?? []);
  const [error, setError] = useState("");
  const nameId = `group-${group?.id ?? NEW}`;
  const field = useRef<HTMLInputElement>(null);
  const accounts = useRef<HTMLFieldSetElement>(null);
  useEffect(() => field.current?.focus(), []);

  function toggle(channel: string, isChosen: boolean) {
    const others = chosen.filter((id) => id !== channel);
    setChosen(isChosen ? [...others, channel] : others);
  }

  async function submit(event: FormEvent) {
    event.preventDefault();
    const problem = problemWith(name.trim(), groups, id);
    if (problem) {
      setError(problem);
      field.current?.focus();
      return;
    }
    if (!channels.some(({ id }) => chosen.includes(id))) {
      setError("Choose at least one account.");
      accounts.current?.querySelector("input")?.focus();
      return;
    }
    try {
      const changes = changesOf(group, name.trim(), chosen);
      if (changes) {
        await inOrder(() => saveGroup(db, id, changes));
      }
      onClose();
    } catch (error) {
      setError(`This browser could not store it. (${error})`);
    }
  }

  return (
    <form onSubmit={submit}>
      <div className="field">
        <label htmlFor={nameId}>Name</label>
        <input
          ref={field}
          id={nameId}
          value={name}
          onChange={(event) => setName(event.currentTarget.value)}
          maxLength={100}
          autoComplete="off"
        />
      </div>
      <fieldset ref={accounts}>
        <legend>Accounts</legend>
        <div className="chips">
          {channels.map((channel) => (
            <ChannelChip
              key={channel.id}
              channel={channel}
              checked={chosen.includes(channel.id)}
              onChange={({ currentTarget }) => toggle(channel.id, currentTarget.checked)}
            />
          ))}
        </div>
      </fieldset>
      <p role="alert" className="error">
        {error}
      </p>
      <div className="actions">
        <button type="submit" className="button">
          Save
        </button>
        <button type="button" className="button secondary" onClick={onClose}>
          Cancel
        </button>
      </div>
    </form>
  );
}

function problemWith(name: string, groups: KnownGroup[], id: string) {
  if (!name) {
    return "Write a name.";
  }
  const isTaken = groups.some((other) => other.id !== id && isSameName(other.name, name));
  return isTaken && `There is already a group called “${name}”.`;
}

/** Only what the user changed, so that the rest can still change on another device. */
function changesOf(
  group: KnownGroup | undefined,
  name: string,
  chosen: string[],
): GroupChanges | undefined {
  const before = group?.channels ?? [];
  const add = chosen.filter((id) => !before.includes(id));
  const remove = before.filter((id) => !chosen.includes(id));
  const isRenamed = name !== group?.name;
  if (!isRenamed && add.length + remove.length === 0) {
    return undefined;
  }
  return { is_new: !group, ...(isRenamed && { name }), add, remove };
}
