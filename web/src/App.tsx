import { BrowserRouter } from "react-router";
import { SetUp, SignIn } from "./Auth";
import { Shell } from "./Shell";
import { Unreachable } from "./Unreachable";
import { UpdateBanner } from "./UpdateBanner";
import { useSession } from "./useSession";

export function App() {
  return (
    <>
      <CurrentView />
      <UpdateBanner />
    </>
  );
}

function CurrentView() {
  const { state, offline, check, update } = useSession();
  switch (state) {
    case "loading":
      return <p className="loading">Connecting to Piggy…</p>;
    case "unreachable":
      return <Unreachable onRetry={check} />;
    case "setup":
      return <SetUp onSignedIn={() => update("signed_in")} onAlreadySetUp={check} />;
    case "signed_out":
      return <SignIn onSignedIn={() => update("signed_in")} />;
    case "signed_in":
      return (
        <BrowserRouter>
          <Shell offline={offline} onSignedOut={() => update("signed_out")} />
        </BrowserRouter>
      );
  }
}
