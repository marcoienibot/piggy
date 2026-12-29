import { Component, type ReactNode } from "react";
import { Card } from "./Card";

/** Shown instead of an empty page, for example when the browser gives no access to its storage. */
export class CrashScreen extends Component<{ children: ReactNode }, { error?: unknown }> {
  state: { error?: unknown } = {};

  static getDerivedStateFromError(error: unknown) {
    return { error };
  }

  render() {
    if (this.state.error === undefined) {
      return this.props.children;
    }
    return (
      <Card title="Piggy stopped">
        <p>
          Something went wrong in this browser. What you wrote is still stored. If reloading does
          not help, check that this site may store data: private windows and strict settings can
          prevent it.
        </p>
        <p className="error">{String(this.state.error)}</p>
        <button type="button" className="button" onClick={() => location.reload()}>
          Reload
        </button>
      </Card>
    );
  }
}
