import { useState } from "react";
import { BrowserRouter } from "react-router";
import { SetUp, SignIn } from "./Auth";
import { CrashScreen } from "./CrashScreen";
import { OfflineContext } from "./offline";
import { Shell } from "./Shell";
import { useSeeShare } from "./share/SharePage";
import { Unreachable } from "./Unreachable";
import { UpdateBanner } from "./UpdateBanner";
import { useSession } from "./useSession";

export function App() {
  useSeeShare();
  return (
    <>
      <CrashScreen>
        <CurrentView />
      </CrashScreen>
      <UpdateBanner />
    </>
  );
}

function CurrentView() {
  const { state, offline, check, update } = useSession();
  const [problem, setProblem] = useState("");
  switch (state) {
    case "loading":
      return <p className="loading">Connecting to Piggy…</p>;
    case "unreachable":
      return <Unreachable onRetry={check} />;
    case "setup":
      return <SetUp onSignedIn={() => update("signed_in")} onAlreadySetUp={check} />;
    case "signed_out":
      return (
        <SignIn
          problem={problem}
          onSignedIn={() => {
            setProblem("");
            update("signed_in");
          }}
        />
      );
    case "signed_in":
      return (
        <BrowserRouter>
          <OfflineContext value={offline}>
            <Shell
              offline={offline}
              onTrouble={check}
              onSignedOut={(problem = "") => {
                setProblem(problem);
                update("signed_out");
              }}
            />
          </OfflineContext>
        </BrowserRouter>
      );
  }
}
