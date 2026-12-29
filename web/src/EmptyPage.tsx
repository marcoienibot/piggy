import type { ReactNode } from "react";
import { PageHeading } from "./PageHeading";

export function EmptyPage(props: { title: string; heading: string; children: ReactNode }) {
  return (
    <>
      <PageHeading title={props.title} />
      <div className="empty">
        <h2>{props.heading}</h2>
        <p>{props.children}</p>
      </div>
    </>
  );
}
