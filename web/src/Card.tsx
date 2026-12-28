import type { ReactNode } from "react";
import { usePageTitle } from "./usePageTitle";

/** The centered page used for everything outside the signed-in app. */
export function Card({ title, children }: { title: string; children: ReactNode }) {
  usePageTitle(title);
  return (
    <main className="card-page">
      <div className="card">
        <img src="/favicon.svg" alt="" width="48" height="48" />
        <h1>{title}</h1>
        {children}
      </div>
    </main>
  );
}
