import { Link, useLocation } from "react-router";

/** What the user can do with something that they have just connected. */
export function NextStep(props: {
  /** Such as "Bluesky". */
  what: string;
  /** Its channels arrive by sync. Before that, a draft could not offer them. */
  isReady: boolean;
}) {
  /** The address of the one from which a link has led here. */
  const draft = (useLocation().state as { draft?: string } | null)?.draft;
  return (
    <p role="status">
      {props.isReady && (
        <>
          You can choose {props.what} in a draft now.{" "}
          <Link to={draft ?? "/drafts"}>{draft ? "Back to your draft" : "Go to your drafts"}</Link>
        </>
      )}
    </p>
  );
}
