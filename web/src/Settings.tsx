import { useLiveQuery } from "dexie-react-hooks";
import { type ReactNode, useEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { Link, useLocation } from "react-router";
import { AiSettings } from "./ai/AiSettings";
import { signOut, Unreachable } from "./api";
import { ChangePassword } from "./ChangePassword";
import { changes } from "./changes";
import { ChannelList } from "./channels/ChannelList";
import { Accounts } from "./connections/Accounts";
import { Connections } from "./connections/Connections";
import { Groups } from "./groups/Groups";
import { showFocused } from "./keyboard";
import { Notifications } from "./notifications/Notifications";
import { endNotifications } from "./notifications/push";
import { PageHeading } from "./PageHeading";
import { AddressBook } from "./people/AddressBook";
import { PostingTimes } from "./publish/PostingTimes";
import { forgetAllShares } from "./share/kept";
import { db, unsavedChanges, wipe } from "./sync/db";
import { Tokens } from "./tokens/Tokens";

interface Props {
  stopSync: () => void;
  /** `problem` is what the user should know about the drafts in this browser. */
  onSignedOut: (problem?: string) => void;
}

/** Where the posts go. */
export function AccountSettings() {
  return (
    <SettingsPage part="Accounts">
      <Accounts />
      <Connections />
      <ChannelList />
      <Groups />
    </SettingsPage>
  );
}

export function GeneralSettings({ onShortcuts, ...props }: Props & { onShortcuts: () => void }) {
  return (
    <SettingsPage part="General">
      <PostingTimes />
      <AddressBook />
      <AiSettings />
      <Tokens />
      <section className="panel">
        <h2>This browser</h2>
        <p>
          Your drafts are also stored in this browser, so that you can write without a connection.
        </p>
        <StorageNote />
        <Notifications />
        <button type="button" className="button secondary" onClick={onShortcuts}>
          Keyboard shortcuts
        </button>
      </section>
      <ChangePassword />
      <Session {...props} />
    </SettingsPage>
  );
}

const PARTS = [
  { part: "Accounts", to: "/settings" },
  { part: "General", to: "/settings/general" },
] as const;

function SettingsPage(props: { part: (typeof PARTS)[number]["part"]; children: ReactNode }) {
  const { state } = useLocation();
  useFocusInView();
  return (
    <>
      <PageHeading title="Settings" part={props.part} />
      <ul className="tabs">
        {PARTS.map(({ part, to }) => (
          <li key={part}>
            {/* The state has the draft that the user came from. */}
            <Link
              className="tab"
              to={to}
              state={state}
              aria-current={part === props.part ? "page" : undefined}
            >
              {part}
            </Link>
          </li>
        ))}
      </ul>
      {props.children}
    </>
  );
}

/**
 * The panels get their content one after the other, and each one pushes down what is below it. That could take the field that
 * has the focus off the screen while the user writes there.
 */
function useFocusInView() {
  useEffect(() => {
    const observer = new ResizeObserver(showFocused);
    observer.observe(document.body);
    // Whoever scrolls is looking at something else.
    const stop = () => observer.disconnect();
    const events = ["wheel", "touchmove"];
    for (const event of events) {
      addEventListener(event, stop, { passive: true });
    }
    return () => {
      stop();
      for (const event of events) {
        removeEventListener(event, stop);
      }
    };
  }, []);
}

function StorageNote() {
  const [isKept, setIsKept] = useState<boolean>();
  useEffect(() => {
    navigator.storage?.persisted?.().then(setIsKept, console.error);
  }, []);
  if (isKept === undefined) {
    return null;
  }
  return (
    <p className="muted">
      {isKept
        ? "The browser keeps them until you sign out."
        : "The browser may delete them when your device runs out of space. What is saved on the server is safe. Installing Piggy as an app usually prevents this."}
    </p>
  );
}

function Session({ stopSync, onSignedOut }: Props) {
  const unsaved = useLiveQuery(() => unsavedChanges(db)) ?? [];
  const [asking, setAsking] = useState(false);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const heading = useRef<HTMLHeadingElement>(null);

  const isWarning = asking && unsaved.length > 0;

  async function submit() {
    if (busy) {
      return;
    }
    if (!asking && (await unsavedChanges(db)).length > 0) {
      flushSync(() => setAsking(true));
      // The warning pushes the button down, and now it deletes something.
      showFocused();
      return;
    }
    setBusy(true);
    setError("");
    try {
      await signOut();
    } catch (error) {
      setBusy(false);
      setError(
        error instanceof Unreachable
          ? "You are still signed in: signing out needs the server, and Piggy cannot be reached. Try again when you are back online."
          : String(error instanceof Error ? error.message : error),
      );
      return;
    }
    endNotifications().catch(console.error);
    // An answer that arrives late must not bring back what is deleted here.
    stopSync();
    try {
      // It does nothing if this browser got a change to lose that the user was not asked about.
      const isWiped = await wipe(db, isWarning ? unsaved : []);
      await forgetAllShares();
      onSignedOut(
        isWiped
          ? undefined
          : "You are signed out, but this browser still has your drafts, because one of them changed in the meantime. To delete them, sign in and sign out again.",
      );
    } catch (error) {
      onSignedOut(
        `You are signed out, but this browser did not delete your drafts. Delete the data of this site in the settings of the browser. (${error})`,
      );
    }
  }

  /** The button goes away, and the focus must not get lost with it. */
  function stay() {
    setAsking(false);
    heading.current?.focus();
  }

  let label = isWarning ? "Sign out and delete them" : "Sign out";
  if (busy) {
    label = "Signing out…";
  }
  return (
    <section className="panel">
      <h2 ref={heading} tabIndex={-1}>
        Session
      </h2>
      <p>You are signed in on this browser. Signing out deletes your drafts from it.</p>
      <div role="alert" className="error">
        {isWarning && (
          <p>
            {changes(unsaved.length, "is", "are")} not saved on the server. If you sign out now,
            this work is lost for good.
          </p>
        )}
        {error && <p>{error}</p>}
      </div>
      <div className="actions">
        <button type="button" className="button secondary" onClick={submit}>
          {label}
        </button>
        {isWarning && !busy && (
          <button type="button" className="button" onClick={stay}>
            Stay signed in
          </button>
        )}
      </div>
    </section>
  );
}
