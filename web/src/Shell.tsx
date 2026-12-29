import type { ReactNode } from "react";
import { Navigate, NavLink, Route, Routes } from "react-router";
import { DraftList } from "./drafts/DraftList";
import { DraftPage } from "./drafts/DraftPage";
import { EmptyPage } from "./EmptyPage";
import { NoticeProvider } from "./Notice";
import { Settings } from "./Settings";
import { SyncStatus } from "./SyncStatus";
import { useEngine } from "./sync/useSync";

export function Shell(props: { offline: boolean; onTrouble: () => void; onSignedOut: () => void }) {
  const stopSync = useEngine(props.offline, props.onTrouble);
  return (
    <div className="shell">
      <nav aria-label="Main">
        <div className="brand">
          <img src="/favicon.svg" alt="" width="28" height="28" />
          Piggy
        </div>
        <Tab to="/drafts" label="Drafts">
          <path d="M4 20h4L19 9l-4-4L4 16zM13 7l4 4" />
        </Tab>
        <Tab to="/scheduled" label="Scheduled">
          <path d="M12 7v5l3 2M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18" />
        </Tab>
        <Tab to="/published" label="Published">
          <path d="M20 4 3 11l6 3 3 6zM9 14l4-4" />
        </Tab>
        <Tab to="/settings" label="Settings">
          <path d="M4 7h9M17 7h3M4 17h3M11 17h9M15 5v4M9 15v4" />
        </Tab>
      </nav>
      <main>
        <SyncStatus offline={props.offline} />
        <NoticeProvider>
          <Routes>
            <Route path="/drafts" element={<DraftList />} />
            <Route path="/drafts/:id" element={<DraftPage />} />
            <Route
              path="/scheduled"
              element={
                <EmptyPage title="Scheduled" heading="Nothing scheduled">
                  Posts waiting for their time will be listed here.
                </EmptyPage>
              }
            />
            <Route
              path="/published"
              element={
                <EmptyPage title="Published" heading="Nothing published yet">
                  Posts that went out will be listed here.
                </EmptyPage>
              }
            />
            <Route
              path="/settings"
              element={<Settings stopSync={stopSync} onSignedOut={props.onSignedOut} />}
            />
            <Route path="*" element={<Navigate to="/drafts" replace />} />
          </Routes>
        </NoticeProvider>
      </main>
    </div>
  );
}

/** `NavLink` sets `aria-current` on the open page. */
function Tab(props: { to: string; label: string; children: ReactNode }) {
  return (
    <NavLink to={props.to}>
      <svg viewBox="0 0 24 24" aria-hidden="true">
        {props.children}
      </svg>
      {props.label}
    </NavLink>
  );
}
