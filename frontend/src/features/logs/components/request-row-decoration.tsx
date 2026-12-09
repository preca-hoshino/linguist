import { memo, useEffect, useRef, useState } from "react";

const REDUCED_MOTION = "(prefers-reduced-motion: reduce)";
// Slightly longer than the CSS fade so a settling row keeps its border until it is invisible.
const RIBBON_EXIT_MS = 260;
let ribbonObserver: IntersectionObserver | undefined;

function observeRibbon(element: SVGSVGElement) {
  if (!("IntersectionObserver" in window)) {
    element.setAttribute("data-onscreen", "");
    return;
  }
  ribbonObserver ??= new IntersectionObserver((entries) => {
    for (const entry of entries) entry.target.toggleAttribute("data-onscreen", entry.isIntersecting);
  });
  ribbonObserver.observe(element);
  return () => { ribbonObserver?.unobserve(element); };
}

function RequestRibbon() {
  const ref = useRef<SVGSVGElement>(null);
  useEffect(() => ref.current ? observeRibbon(ref.current) : undefined, []);
  return (
    <svg ref={ref} className="logs-row-ribbon" aria-hidden="true" focusable="false">
      <rect className="logs-row-ribbon-track" />
      <rect className="logs-row-ribbon-sweep" pathLength={100} />
      <rect className="logs-row-ribbon-sweep logs-row-ribbon-tip" pathLength={100} />
    </svg>
  );
}

export const RequestRowDecoration = memo(function RequestRowDecoration({ rowVersion, active }: { rowVersion: object; active: boolean }) {
  const previous = useRef(rowVersion);
  const pulseRef = useRef<HTMLSpanElement>(null);
  const [retainRibbon, setRetainRibbon] = useState(active);

  useEffect(() => {
    if (active) {
      setRetainRibbon(true);
    } else if (retainRibbon) {
      const timeout = window.setTimeout(() => { setRetainRibbon(false); }, RIBBON_EXIT_MS);
      return () => { window.clearTimeout(timeout); };
    }
  }, [active, retainRibbon]);

  useEffect(() => {
    if (previous.current === rowVersion) return;
    previous.current = rowVersion;
    if (window.matchMedia(REDUCED_MOTION).matches) return;
    const pulse = pulseRef.current?.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 340, easing: "ease-out" });
    return () => { pulse?.cancel(); };
  }, [rowVersion]);

  return (
    <>
      <span ref={pulseRef} className="logs-row-pulse" aria-hidden="true" />
      {active || retainRibbon ? <RequestRibbon /> : null}
    </>
  );
});
