import { useEffect, useState } from "react";
import { useChannels } from "../channels/useChannels";
import { useAction } from "../useAction";
import { isSupported, isTurnedOn, needsHomeScreen, obstacle, turnOff, turnOn } from "./push";

/** Turns notifications on and off, for this browser only. */
export function Notifications() {
  return (
    <>
      <p>
        Piggy can send you a notification when a post needs you, for example because it was not
        published. It also arrives while Piggy is closed.
      </p>
      {isSupported() ? <Switch /> : <p className="muted">{whyNot()}</p>}
    </>
  );
}

function whyNot() {
  return needsHomeScreen()
    ? 'On an iPhone or iPad, this only works in the app: tap Share, then "Add to Home Screen", and open Piggy from there.'
    : "This browser cannot do that.";
}

function Switch() {
  const [isOn, setIsOn] = useState<boolean>();
  const { busy, error, run } = useAction();
  const channels = [...(useChannels()?.values() ?? [])];
  const isLate = channels.some(({ service, state }) => service !== "direct" && state !== "gone");
  useEffect(() => {
    isTurnedOn()
      .catch(() => false)
      .then(setIsOn);
  }, []);
  if (isOn === undefined) {
    return null;
  }

  function change() {
    run(async () => {
      await (isOn ? turnOff : turnOn)();
      setIsOn(!isOn);
    });
  }

  const label = isOn ? "Turn off notifications" : "Turn on notifications";
  return (
    <>
      {isLate && (
        <p className="muted">
          For posts that go out through Buffer or Postiz, it can be late: Piggy asks there only
          while it is open.
        </p>
      )}
      <p role="status">{isOn && "Notifications are on in this browser."}</p>
      <p role="alert" className="error">
        {error || (!isOn && obstacle())}
      </p>
      <button type="button" className="button secondary" onClick={change}>
        {busy ? "One moment…" : label}
      </button>
    </>
  );
}
