import { useRef, useState } from "react";
import { Form, NewPasswordField, PasswordField } from "./Auth";
import { changePassword, Unreachable } from "./api";

const NO_ANSWER =
  "Piggy did not answer, so the password may have changed already. Check your connection and try again.";

export function ChangePassword() {
  const [isChanging, setIsChanging] = useState(false);
  const [isDone, setIsDone] = useState(false);
  const heading = useRef<HTMLHeadingElement>(null);

  /** The button that was used goes away, and the focus must not get lost with it. */
  function show(isChanging: boolean, isDone = false) {
    setIsChanging(isChanging);
    setIsDone(isDone);
    heading.current?.focus();
  }

  async function submit(form: FormData) {
    try {
      await changePassword(String(form.get("current")), String(form.get("password")));
    } catch (error) {
      throw error instanceof Unreachable ? new Error(NO_ANSWER) : error;
    }
    show(false, true);
  }

  return (
    <section className="panel">
      <h2 ref={heading} tabIndex={-1}>
        Password
      </h2>
      <p>
        A new password signs out all other browsers. Your AI agents keep working, because they use
        tokens instead. To stop one, revoke its token under “AI agents”.
      </p>
      <p role="status">{isDone && "The password is changed. All other browsers are signed out."}</p>
      {isChanging ? (
        <Form action={submit} submitLabel="Change password" onCancel={() => show(false)}>
          <PasswordField label="Current password" name="current" autoComplete="current-password" />
          <NewPasswordField label="New password" />
        </Form>
      ) : (
        <button type="button" className="button secondary" onClick={() => show(true)}>
          Change password
        </button>
      )}
    </section>
  );
}
