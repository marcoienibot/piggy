import { useEffect, useRef } from "react";
import { usePageTitle } from "./usePageTitle";

/** Takes the focus when its page opens, so that screen readers announce the new page. */
export function PageHeading({ title }: { title: string }) {
  usePageTitle(title);
  const heading = useRef<HTMLHeadingElement>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: a new title means a new page
  useEffect(() => heading.current?.focus(), [title]);
  return (
    <h1 ref={heading} tabIndex={-1}>
      {title}
    </h1>
  );
}
