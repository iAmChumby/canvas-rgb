/** The four things canvas-rgb does, in Luke's words. Facts from README.md only. */
const FEATURES = [
  {
    title: "Lighting",
    text: "Signal effects that stick to basic canvas drawing run here unchanged. Same HTML files, drawn in Rust with no browser underneath. Group your lights and one effect runs across the lot.",
  },
  {
    title: "Fans",
    text: "Curves per header, with BIOS taking the fans back the moment the service dies or a sensor goes quiet.",
  },
  {
    title: "Mouse and controller",
    text: "Over the 2.4G receiver (or a USB cable for the Ultimate 2), the X6 and 8BitDo apps can stay closed for the settings Canvas covers. Over Bluetooth you see the controller's buttons, sticks, triggers and battery. Firmware updates, the mouse's button map, and the controller's other buttons and motor strengths still need the maker's app.",
  },
  {
    title: "For developers",
    text: "There's a local API on port 9430. The CLI talks to it too, and --json makes almost all of it scriptable. New effects are one HTML file.",
  },
];

export function Features() {
  return (
    <section className="site-section" id="features">
      <div className="site-section-head">
        <h2 className="site-h2">Same job. Then some.</h2>
      </div>
      <div className="site-features">
        {FEATURES.map((f) => (
          <div className="site-feature" key={f.title}>
            <h3 className="site-feature-title">{f.title}</h3>
            <p className="site-feature-text">{f.text}</p>
          </div>
        ))}
      </div>
    </section>
  );
}
