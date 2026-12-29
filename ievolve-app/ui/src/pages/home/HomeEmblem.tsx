import { Atom } from '../../components/ui';
import './HomeEmblem.css';

// Follow the center lines of the three ribbons in the original 560 × 560 artwork.
const orbits = [
  { cx: 276, cy: 288, rx: 254, ry: 97, angle: -1 },
  { cx: 272, cy: 280, rx: 249, ry: 111, angle: -75 },
  { cx: 278, cy: 278, rx: 250, ry: 82, angle: 44 },
];

export function HomeEmblem() {
  return <div className="home-emblem" aria-hidden="true">
    <span className="home-sheen"/>
    <svg className="home-trails" viewBox="0 0 1056 258" focusable="false">
      <path pathLength="100" d="M4 108 C68 70 118 101 172 123 S296 185 375 156 S542 61 627 104 S768 237 865 137 S996 13 1052 144"/>
      <path pathLength="100" d="M4 121 C64 211 106 178 172 123 S290 51 375 156 S547 176 627 104 S767 83 865 137 S997 98 1052 164"/>
    </svg>
    <div className="home-nucleus">
      <Atom size={96}/>
      <svg viewBox="0 0 560 560" focusable="false">
        {orbits.map(({ angle, ...ring }) =>
          <g key={angle} transform={`rotate(${angle} ${ring.cx} ${ring.cy})`}>
            <ellipse {...ring} pathLength="100" strokeDasharray="6 94" strokeWidth="12" opacity=".5"/>
            <ellipse {...ring} pathLength="100" strokeDasharray=".35 99.65" strokeWidth="22"/>
          </g>)}
        <circle cx="284" cy="272" r="32"/>
      </svg>
    </div>
  </div>;
}
