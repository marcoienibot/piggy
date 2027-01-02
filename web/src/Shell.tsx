import { type MouseEvent, useRef, useState } from "react";
import { Navigate, Route, Routes, useLinkClickHandler, useLocation, useMatch } from "react-router";
import { AiProvider } from "./ai/AiProvider";
import { DraftList } from "./drafts/DraftList";
import { DraftPage } from "./drafts/DraftPage";
import { Icon } from "./Icon";
import { IconButton } from "./IconButton";
import { ICONS } from "./icons";
import { NoticeProvider } from "./Notice";
import { useNotifications } from "./notifications/useNotifications";
import { PublishedPage } from "./publish/PublishedPage";
import { isLive, isOpen } from "./publish/progress";
import { ScheduledPage } from "./publish/ScheduledPage";
import { useAttentionCount, useProgress } from "./publish/usePublishing";
import { AccountSettings, GeneralSettings } from "./Settings";
import { SyncStatus } from "./SyncStatus";
import { SharePage, useOpenShared } from "./share/SharePage";
import { ShortcutList } from "./shortcuts/ShortcutList";
import { useShortcuts } from "./shortcuts/useShortcuts";
import { useEngine } from "./sync/useSync";
import { Tooltip } from "./Tooltip";

/** How soon a press belongs to the one before it. */
const DOUBLE_MS = 300;

export function Shell(props: {
  offline: boolean;
  onTrouble: () => void;
  onSignedOut: (problem?: string) => void;
}) {
  const stopSync = useEngine(props.offline, props.onTrouble);
  const attention = useAttentionCount();
  const post = useMatch("/drafts/:id")?.params.id;
  const { key } = useLocation();
  /** The page on which the user opened the list of shortcuts. */
  const [listAt, setListAt] = useState<string>();
  const showList = () => setListAt(key);
  if (listAt && listAt !== key) {
    // Otherwise it would come back together with the page.
    setListAt(undefined);
  }
  useShortcuts(showList);
  useOpenShared();
  useNotifications(props.offline);
  /** The last press of the mouse or a finger: on which page, in which dialog, and when. */
  const pressed = useRef<{ page?: string; dialog: Element | null; time: number }>({
    dialog: null,
    time: 0,
  });
  /**
   * The second click of a double click on a link arrives on the page that the first one has opened, at whatever is there.
   * In the same way, one that opens or closes a dialog arrives at what is there then.
   */
  function dropLate(event: MouseEvent) {
    // It comes from the keyboard or a screen reader.
    if (event.detail === 0) {
      return;
    }
    const last = pressed.current;
    const time = event.timeStamp;
    const dialog = (event.target as Element).closest("dialog");
    const isOther = last.dialog !== dialog;
    const isSecond = event.detail > 1 && (isOther || last.page !== key);
    // Firefox says 1 for both taps of a finger. Nobody can aim at something new that fast.
    const isSoon = isOther && time - last.time < DOUBLE_MS;
    if (isSecond || isSoon) {
      event.preventDefault();
      event.stopPropagation();
      // The click comes after the button of the mouse went down.
      last.time = time;
    } else {
      pressed.current = { page: key, dialog, time };
    }
  }
  return (
    // The list of a select opens when the button of the mouse goes down.
    <div className="shell" onMouseDownCapture={dropLate} onClickCapture={dropLate}>
      <nav aria-label="Main">
        <div className="brand">
          <img src="/favicon.svg" alt="" width="28" height="28" />
          Piggy
        </div>
        <Tabs key={post} post={post} attention={attention} />
        <IconButton
          icon={ICONS.help}
          label="Keyboard shortcuts"
          onClick={({ currentTarget }) => {
            // The list gives the focus back to what has it now. Safari does not give it to a button that is clicked.
            currentTarget.focus();
            showList();
          }}
        />
      </nav>
      <main>
        <SyncStatus offline={props.offline} />
        <AiProvider offline={props.offline}>
          <NoticeProvider>
            <Routes>
              {/* With a key, a link from a search to the whole list opens it like any other page. */}
              <Route path="/drafts" element={<DraftList key={key} />} />
              <Route path="/drafts/:id" element={<DraftPage />} />
              <Route path="/share" element={<SharePage key={key} />} />
              <Route path="/scheduled" element={<ScheduledPage key={key} />} />
              <Route path="/published" element={<PublishedPage key={key} />} />
              <Route path="/settings" element={<AccountSettings />} />
              <Route
                path="/settings/general"
                element={
                  <GeneralSettings
                    stopSync={stopSync}
                    onSignedOut={props.onSignedOut}
                    onShortcuts={showList}
                  />
                }
              />
              <Route path="*" element={<Navigate to="/drafts" replace />} />
            </Routes>
          </NoticeProvider>
        </AiProvider>
      </main>
      {listAt && <ShortcutList onClose={() => setListAt(undefined)} />}
      {/* An old browser would show it all the time. */}
      {"showPopover" in HTMLElement.prototype && <Tooltip />}
    </div>
  );
}

/** All posts have the same address, so what became of the open one tells which page lists it. */
function Tabs({ post = "", attention }: { post?: string; attention: number }) {
  const progress = useProgress(post);
  const { pathname } = useLocation();
  // The settings have more than one page.
  let open: string | undefined = pathname.startsWith("/settings") ? "/settings" : pathname;
  if (post) {
    const list = progress?.some(isOpen) ? "/scheduled" : "/published";
    open = progress && (progress.some(isLive) ? list : "/drafts");
  }
  const tabs = [
    { to: "/drafts", label: "Drafts", icon: ICONS.edit },
    {
      to: "/scheduled",
      label: "Scheduled",
      icon: "M12 7v5l3 2M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18",
      attention,
    },
    { to: "/published", label: "Published", icon: "M20 4 3 11l6 3 3 6zM9 14l4-4" },
    { to: "/settings", label: "Settings", icon: "M4 7h9M17 7h3M4 17h3M11 17h9M15 5v4M9 15v4" },
  ];
  return tabs.map((tab) => <Tab key={tab.to} {...tab} isOpen={tab.to === open} />);
}

function Tab(props: {
  to: string;
  label: string;
  icon: string;
  attention?: number;
  isOpen: boolean;
}) {
  const open = useLinkClickHandler<HTMLAnchorElement>(props.to, { replace: false });
  const openAgain = useLinkClickHandler<HTMLAnchorElement>(props.to, { replace: true });
  return (
    <a
      href={props.to}
      aria-current={props.isOpen ? "page" : undefined}
      onClick={(event) => {
        // The router would compare it with the address that it knows, which is without a search.
        const isHere = location.href === event.currentTarget.href;
        (isHere ? openAgain : open)(event);
      }}
    >
      <Icon path={props.icon} />
      {props.label}
      {Boolean(props.attention) && (
        <span className="attention">
          {props.attention}
          <span className="visually-hidden">
            {props.attention === 1 ? " needs" : " need"} your attention
          </span>
        </span>
      )}
    </a>
  );
}
