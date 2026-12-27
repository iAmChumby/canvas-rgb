/**
 * Compact credits list below the download section, keeping every name and link from today's
 * Thanks component.
 */

const CREDITS = [
  { name: "OpenRGB", href: "https://codeberg.org/OpenRGB/OpenRGB" },
  { name: "Hypercolor", href: "https://github.com/hyperb1iss/hypercolor" },
  { name: "PawnIO", href: "https://github.com/namazso/PawnIO" },
  { name: "nct6687d", href: "https://github.com/Fred78290/nct6687d" },
  { name: "LibreHardwareMonitor", href: "https://github.com/LibreHardwareMonitor/LibreHardwareMonitor" },
  { name: "ATKsoft", href: "https://github.com/grivia0/ATKsoft" },
  { name: "prodmutant", href: "https://github.com/prodmutant/Attack-Shark-X3" },
  { name: "AlternativeLua", href: "https://github.com/AlternativeLua/attack-shark-x3-driver" },
  { name: "DavBfr", href: "https://github.com/DavBfr/shark-x3" },
  { name: "libratbag", href: "https://github.com/libratbag/libratbag" },
  { name: "8bitdo-Linux-Software", href: "https://github.com/ascendedent/8bitdo-Linux-Software" },
  { name: "SDL", href: "https://github.com/libsdl-org/SDL" },
  { name: "SignalRGB", href: "https://signalrgb.com" },
];

export function ThanksList() {
  return (
    <section id="thanks" className="fp-pad fp-thanks" aria-labelledby="thanks-heading">
      <h2 id="thanks-heading" className="fp-thanks-title">
        Thanks
      </h2>
      <ul className="fp-thanks-list">
        {CREDITS.map((c) => (
          <li key={c.href}>
            <a href={c.href}>{c.name}</a>
          </li>
        ))}
      </ul>
      <p className="fp-thanks-more">
        Details in{" "}
        <a href="https://github.com/iAmChumby/canvas-rgb/blob/main/docs/thanks.md">
          docs/thanks.md
        </a>
        .
      </p>
    </section>
  );
}
