import { FrontPage } from "../components/front/FrontPage";
import { DOWNLOAD, Install, VERSION } from "../components/Install";
import "./front.css";

export default function Page() {
  return (
    <FrontPage
      version={VERSION}
      downloadUrl={DOWNLOAD}
      installSlot={<Install />}
    />
  );
}
