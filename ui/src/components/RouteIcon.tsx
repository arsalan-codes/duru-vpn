import "./routes.css";

// Inline marks avoid network requests to providers when browsing settings.
const marks: Record<string, [string,string]> = {
  auto: ["#187bed","M14 2 4 14h7l-1 8 10-13h-7z"],
  tor: ["#8748ad","M12 2c1 6 8 7 8 12a8 8 0 1 1-16 0c0-5 7-6 8-12zm0 5c0 3-4 4-4 8a4 4 0 0 0 8 0c0-4-4-5-4-8zm0 4v8"],
  aether: ["#ec8020","M3 16a4 4 0 0 1 3-7 6 6 0 0 1 12 1 4 4 0 0 1 2 8H5m2-4h9m-6-3h4"],
  proton: ["#7255e9","M3 5q0-2 2-1l16 5-12 12L3 5zm0 0 9 10 9-6M9 21l3-6"],
  psiphon: ["#d64448","M7 21V4h7a5 5 0 0 1 0 10h-4V8h4a1 1 0 0 1 0 2"],
  subscription: ["#0b9a79","m3 8 9-5 9 5-9 5zM3 12l9 5 9-5M3 16l9 5 9-5"],
  lantern: ["#059aae","M9 5V4a3 3 0 0 1 6 0v1M6 6h12l-2 12H8L6 6zm1 15h10m-5-6v-5"],
  chain: ["#516582","M10 14l4-4m-5 0-4 4a4 4 0 0 0 6 6l4-4m0-2 4-4a4 4 0 0 0-6-6L9 8"],
  "dns-tunnel": ["#7c3aed","M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zm0 0c3 2 4 5 4 9s-1 7-4 9m0-18c-3 2-4 5-4 9s1 7 4 9M3 12h18M5 7h14M5 17h14"],
  xray: ["#2263b6","M5 4l14 16M5 20 19 4"],
  "sing-box": ["#208e82","m3 7 9-5 9 5v10l-9 5-9-5zm0 0 9 5 9-5m-9 5v10"],
  youtube: ["#e22","M3 6h18v12H3zm7 3 5 3-5 3z"],
  gemini: ["#5677e9","M12 2Q12 12 22 12Q12 12 12 22Q12 12 2 12Q12 12 12 2"],
  claude: ["#cf6341","M12 2v20M2 12h20M5 5l14 14M5 19 19 5M8 3l8 18M3 8l18 8M3 16l18-8M8 21l8-18"],
  chatgpt: ["#11856f","m12 3 8 5v8l-8 5-8-5V8zm0 0v9l8 4M4 16l8-4m-8-4 8 4 8-4m-8 4v9"],
};

export function RouteIcon({name}:{name:string}) {
  const mark = marks[name.toLowerCase()];
  return <svg className="route-icon" viewBox="0 0 24 24" aria-hidden="true" style={{background:mark?.[0] ?? "#4267af"}}>
    {mark ? <path d={mark[1]} stroke="white" fill="none" strokeWidth="1.85" strokeLinejoin="round" strokeLinecap="round"/> :
      <text x="12" y="18" textAnchor="middle" fill="white" fontSize="17" fontWeight="700">{name[0]}</text>}
  </svg>;
}
