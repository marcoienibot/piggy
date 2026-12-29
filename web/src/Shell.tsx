import { Navigate, NavLink, Route, Routes } from "react-router";
import { AiProvider } from "./ai/AiProvider";
import { DraftList } from "./drafts/DraftList";
import { DraftPage } from "./drafts/DraftPage";
import { Icon } from "./Icon";
import { NoticeProvider } from "./Notice";
import { PublishedPage } from "./publish/PublishedPage";
import { ScheduledPage } from "./publish/ScheduledPage";
import { useAttentionCount } from "./publish/usePublishing";
import { Settings } from "./Settings";
import { SyncStatus } from "./SyncStatus";
import { useEngine } from "./sync/useSync";

export function Shell(props: {
  offline: boolean;
  onTrouble: () => void;
  onSignedOut: (problem?: string) => void;
}) {
  const stopSync = useEngine(props.offline, props.onTrouble);
  const attention = useAttentionCount();
  return (
    <div className="shell">
      <nav aria-label="Main">
        <div className="brand">
          <img src="/favicon.svg" alt="" width="28" height="28" />
          Piggy
        </div>
        <Tab to="/drafts" label="Drafts" icon="M4 20h4L19 9l-4-4L4 16zM13 7l4 4" />
        <Tab
          to="/scheduled"
          label="Scheduled"
          attention={attention}
          icon="M12 7v5l3 2M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18"
        />
        <Tab to="/published" label="Published" icon="M20 4 3 11l6 3 3 6zM9 14l4-4" />
        <Tab to="/settings" label="Settings" icon="M4 7h9M17 7h3M4 17h3M11 17h9M15 5v4M9 15v4" />
      </nav>
      <main>
        <SyncStatus offline={props.offline} />
        <AiProvider offline={props.offline}>
          <NoticeProvider>
            <Routes>
              <Route path="/drafts" element={<DraftList />} />
              <Route path="/drafts/:id" element={<DraftPage />} />
              <Route path="/scheduled" element={<ScheduledPage />} />
              <Route path="/published" element={<PublishedPage />} />
              <Route
                path="/settings"
                element={<Settings stopSync={stopSync} onSignedOut={props.onSignedOut} />}
              />
              <Route path="*" element={<Navigate to="/drafts" replace />} />
            </Routes>
          </NoticeProvider>
        </AiProvider>
      </main>
    </div>
  );
}

/** `NavLink` sets `aria-current` on the open page. */
function Tab(props: { to: string; label: string; icon: string; attention?: number }) {
  return (
    <NavLink to={props.to}>
      <Icon path={props.icon} />
      {props.label}
      {Boolean(props.attention) && (
        <span className="attention">
          {props.attention}
          <span className="visually-hidden"> need your attention</span>
        </span>
      )}
    </NavLink>
  );
}
