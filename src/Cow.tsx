/**
 * The mark: a kitten on a stool milks a cow, and the udder enjoys it. It is decoration, so it has no name of its own.
 * The kitten milks a few times when it appears, and for as long as the pointer is on it.
 * The app icons in `src-tauri/icons` show the same drawing.
 */
export function Cow() {
  return <svg className="cow" viewBox="0 0 256 240" fill="none" aria-hidden="true"
    stroke="#15120f" strokeWidth="5" strokeLinecap="round" strokeLinejoin="round">
    <g className="tail">
      <path d="M194 62c18 4 20 22 14 40" />
      <path d="M208 98c-9 7-10 19-4 27 9-4 13-17 4-27Z" fill="#15120f" />
    </g>
    {/* The legs on the far side. */}
    <path d="M92 118v80h17v-76M158 118v80h17v-80" fill="#d9d3ca" />
    <path d="M92 188h17v11H92zM158 188h17v11h-17z" fill="#15120f" />
    {/* The udder has a face of its own. */}
    <g className="udder">
      <path d="M106 152v9a6 6 0 0 0 12 0v-9M126 152v9a6 6 0 0 0 12 0v-9M150 152v9a6 6 0 0 0 12 0v-9" fill="#ff9db5" />
      <path d="M91 122c-5 27 12 38 42 38s47-11 42-38Z" fill="#ff9db5" />
      <g stroke="none">
        <circle cx="122" cy="138" r="4.2" fill="#15120f" /><circle cx="145" cy="138" r="4.2" fill="#15120f" />
        <circle cx="123.5" cy="136.5" r="1.4" fill="#fff" /><circle cx="146.5" cy="136.5" r="1.4" fill="#fff" />
        <ellipse cx="111" cy="145" rx="5.5" ry="3.5" fill="#f2708f" /><ellipse cx="156" cy="145" rx="5.5" ry="3.5" fill="#f2708f" />
      </g>
      <path d="M126 144c1 8 14 8 15 0Z" fill="#7a1f2b" strokeWidth="3" />
    </g>
    {/* Body, with patches. */}
    <path d="M70 50c20-10 92-12 112-4 18 8 22 30 20 50-2 24-14 32-38 32H88c-22 0-32-14-32-38 0-18 2-34 14-40Z" fill="#fff" />
    <g fill="#15120f" stroke="none">
      <path d="M96 43c12-2 24-2 34-2 4 10-2 19-14 20-12 0-22-6-20-18Z" />
      <path d="M166 41c8 1 14 2 18 5 14 7 19 25 18 44-12 2-20-4-22-14-2-12-18-16-14-35Z" />
      <path d="M72 112c8-6 20-3 21 6 0 5-2 8-4 10-10 0-17-3-22-9Z" />
    </g>
    {/* The legs on the near side. */}
    <path d="M68 116v82h19v-78M179 118v80h19v-94" fill="#fff" />
    <path d="M68 187h19v12H68zM179 187h19v12h-19z" fill="#15120f" />
    {/* Pail. */}
    <path d="M112 210h60l-6 23h-48Z" fill="#b9c4cc" />
    <ellipse cx="142" cy="210" rx="30" ry="5.5" fill="#fff" />
    <g className="splash" fill="#fff" strokeWidth="3"><circle cx="112" cy="196" r="4" /><circle cx="144.5" cy="194" r="3.2" /><circle cx="172" cy="196" r="2.8" /></g>
    {/* The kitten on its stool. */}
    <g strokeWidth="4.5">
      <path d="M196 218l-7 16M224 218l7 16" strokeWidth="6" />
      <rect x="184" y="211" width="52" height="9" rx="4.5" fill="#e5484d" />
      <path d="M232 206c18 0 18-18 10-26" />
      <path d="M190 211c-3-22 5-34 20-34s25 12 22 34Z" fill="#f5a94b" />
      <path d="M186 142l-2-18 13 9h20l13-9-2 18c5 18-5 30-21 30s-26-12-21-30Z" fill="#f5a94b" />
      <path d="M200 134v7M207 133v9M214 134v7" strokeWidth="3.5" />
      <circle cx="196" cy="150" r="3.5" fill="#15120f" stroke="none" /><circle cx="216" cy="150" r="3.5" fill="#15120f" stroke="none" />
      <path d="M194 158c4-3 8-2 12 1 4-3 8-4 12-1-4 7-20 7-24 0Z" fill="#fff" strokeWidth="3" />
    </g>
    {/* The milk, and the paws that hold on. */}
    <g className="jet"><path d="M157.5 182v27" strokeWidth="8.5" /><path d="M157.5 182v27" stroke="#fff" strokeWidth="3.5" /></g>
    <g className="jet"><path d="M131.5 182v27" strokeWidth="8.5" /><path d="M131.5 182v27" stroke="#fff" strokeWidth="3.5" /></g>
    <g className="paw">
      <path d="M197 188c-12 0-26-4-38-14" strokeWidth="15" /><path d="M197 188c-12 0-26-4-38-14" stroke="#f5a94b" strokeWidth="7" />
      <rect x="146" y="161" width="23" height="18" rx="8" fill="#f5a94b" strokeWidth="4.5" /><path d="M154 173v5M161 173v5" strokeWidth="3" />
    </g>
    <g className="paw">
      <path d="M200 200c-24 2-50-8-66-26" strokeWidth="15" /><path d="M200 200c-24 2-50-8-66-26" stroke="#f5a94b" strokeWidth="7" />
      <rect x="120" y="161" width="23" height="18" rx="8" fill="#f5a94b" strokeWidth="4.5" /><path d="M128 173v5M135 173v5" strokeWidth="3" />
    </g>
    {/* Head. It keeps an eye on the kitten. */}
    <g className="head">
      <path d="M30 34c-6-6-8-14-5-21 8 2 14 8 15 16M68 32c5-6 6-14 2-20-8 2-13 9-13 17" fill="#f3d9a4" />
      <path d="M22 46C10 38 2 42 2 50c3 9 13 12 22 8Z" fill="#15120f" />
      <path d="M76 46c12-8 20-4 20 4-3 9-13 12-22 8Z" fill="#fff" />
      <path d="M22 50c0-16 11-24 27-24s27 8 27 24c0 11-3 18-4 28H26c-1-10-4-17-4-28Z" fill="#fff" />
      <path d="M22 50c0-13 7-21 18-23 5 9 4 20-1 27-4 6-9 9-15 9-1-4-2-8-2-13Z" fill="#15120f" stroke="none" />
      <path d="M18 86c0-13 13-19 31-19s31 6 31 19-13 20-31 20-31-7-31-20Z" fill="#ff9db5" />
      <path d="M37 77v3M61 77v3" strokeWidth="6" />
      <path d="M36 92c7 6 17 6 25-2" strokeWidth="4" />
      <circle cx="35" cy="49" r="9.5" fill="#fff" strokeWidth="3.5" /><circle cx="62" cy="49" r="8.5" fill="#fff" strokeWidth="3.5" />
      <circle cx="39" cy="53" r="4.2" fill="#15120f" stroke="none" /><circle cx="65.5" cy="52.5" r="4" fill="#15120f" stroke="none" />
    </g>
  </svg>;
}
