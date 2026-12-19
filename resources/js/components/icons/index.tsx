import { glyph } from './glyph';

export { glyph, type GlyphComponent, type GlyphProps } from './glyph';

/*
 * The whole set, on a 16-unit grid with 1.5px strokes. Navigation, actions,
 * status, entities and controls. Names that match lucide's (Check, Copy,
 * ChevronDown…) are drop-in replacements for it.
 */

// ---------------------------------------------------------------- navigation

export const Overview = glyph(
    'Overview',
    <>
        <rect x="2" y="2" width="5" height="5" rx="1.2" />
        <rect x="9" y="2" width="5" height="5" rx="1.2" />
        <rect x="2" y="9" width="5" height="5" rx="1.2" />
        <path d="M9 11.5h5M11.5 9v5" />
    </>,
);

export const Site = glyph(
    'Site',
    <>
        <rect x="1.75" y="2.75" width="12.5" height="10.5" rx="1.8" />
        <path d="M1.75 6h12.5" />
        <circle cx="4" cy="4.4" r=".35" />
        <circle cx="5.6" cy="4.4" r=".35" />
    </>,
);

export const Server = glyph(
    'Server',
    <>
        <rect x="2" y="2.5" width="12" height="4.5" rx="1.2" />
        <rect x="2" y="9" width="12" height="4.5" rx="1.2" />
        <path d="M4.5 4.75h1M4.5 11.25h1M9 4.75h2.5M9 11.25h2.5" />
    </>,
);

export const Deploy = glyph(
    'Deploy',
    <>
        <path d="M8 10.5V2.5M5 5.5l3-3 3 3" />
        <path d="M2.5 9.5v2.75c0 .69.56 1.25 1.25 1.25h8.5c.69 0 1.25-.56 1.25-1.25V9.5" />
    </>,
);

export const Diary = glyph(
    'Diary',
    <>
        <path d="M3.5 2.5h7.75c.69 0 1.25.56 1.25 1.25v9.75H4.75A1.25 1.25 0 0 1 3.5 12.25z" />
        <path d="M3.5 12.25c0-.69.56-1.25 1.25-1.25h7.75M6.5 5.5h3.5M6.5 8h2" />
    </>,
);

export const Agent = glyph(
    'Agent',
    <>
        <rect x="3" y="5" width="10" height="8" rx="2.2" />
        <path d="M8 5V2.75M6.25 8.75v.5M9.75 8.75v.5M1.5 8.5v1.5M14.5 8.5v1.5" />
        <circle cx="8" cy="2.4" r=".6" />
    </>,
);

export const Sliders = glyph(
    'Sliders',
    <>
        <path d="M2.5 4.5h6M11.5 4.5h2M2.5 11.5h2M7.5 11.5h6" />
        <circle cx="10" cy="4.5" r="1.5" />
        <circle cx="6" cy="11.5" r="1.5" />
    </>,
);

export const Bell = glyph(
    'Bell',
    <>
        <path d="M4 11.5V7.25a4 4 0 0 1 8 0v4.25l1 1H3z" />
        <path d="M6.75 14h2.5" />
    </>,
);

export const BellOff = glyph(
    'BellOff',
    <>
        <path d="M5.2 4.6A4 4 0 0 1 12 7.25V10M12 12.5H3l1-1V7.25" />
        <path d="M6.75 14h2.5M2.5 2.5l11 11" />
    </>,
);

export const Help = glyph(
    'Help',
    <>
        <circle cx="8" cy="8" r="5.75" />
        <path d="M6.4 6.4a1.7 1.7 0 1 1 2.3 1.6c-.45.2-.7.5-.7 1v.4" />
        <circle cx="8" cy="11.3" r=".2" />
    </>,
);

export const Shield = glyph('Shield', <path d="M8 1.75l5 2v4c0 3-2.1 5.2-5 6.5-2.9-1.3-5-3.5-5-6.5v-4z" />);

export const Team = glyph(
    'Team',
    <>
        <circle cx="6" cy="5.5" r="2.25" />
        <path d="M2 13.25c.4-2.2 2-3.5 4-3.5s3.6 1.3 4 3.5" />
        <path d="M10.5 3.4a2.25 2.25 0 0 1 0 4.2M11.75 9.9c1.2.4 2 1.6 2.25 3.35" />
    </>,
);
export const Users = Team;

export const User = glyph(
    'User',
    <>
        <circle cx="8" cy="5.5" r="2.5" />
        <path d="M3 13.5c.5-2.5 2.5-4 5-4s4.5 1.5 5 4" />
    </>,
);

// ---------------------------------------------------------------- entities

export const Release = glyph(
    'Release',
    <>
        <path d="M2.5 5.25L8 2.5l5.5 2.75v5.5L8 13.5l-5.5-2.75z" />
        <path d="M2.5 5.25L8 8l5.5-2.75M8 8v5.5" />
    </>,
);

export const Worker = glyph(
    'Worker',
    <>
        <path d="M2.5 4.5h8M2.5 8h11M2.5 11.5h6" />
        <path d="M11.5 2.5l2 2-2 2" />
    </>,
);

export const Scheduler = glyph(
    'Scheduler',
    <>
        <rect x="2" y="3" width="12" height="10.5" rx="1.8" />
        <path d="M2 6.25h12M5.25 1.75v2.5M10.75 1.75v2.5" />
        <path d="M8 8.25v2l1.25.75" />
    </>,
);

export const Token = glyph(
    'Token',
    <>
        <circle cx="5.5" cy="10.5" r="3" />
        <path d="M7.6 8.4L13 3M11 5l1.75 1.75M9.5 6.5l1.25 1.25" />
    </>,
);
export const Key = Token;
export const KeyRound = Token;

/** A simple branch glyph for GitHub and git pushes (not the GitHub trademark). */
export const Git = glyph(
    'Git',
    <>
        <circle cx="4.5" cy="3.75" r="1.5" />
        <circle cx="4.5" cy="12.25" r="1.5" />
        <circle cx="11.5" cy="6.25" r="1.5" />
        <path d="M4.5 5.25v5.5M11.5 7.75c0 2-1.5 3-4.5 3.5l-1.25.25" />
    </>,
);

export const Mcp = glyph(
    'Mcp',
    <>
        <path d="M3 9.5l4.75-4.75a1.77 1.77 0 0 1 2.5 2.5L6.5 11" />
        <path d="M6.5 6.75l2.75-2.75a1.77 1.77 0 0 1 2.5 2.5L8.5 9.75" />
        <path d="M7.75 11.75L9.5 10a1.77 1.77 0 0 1 2.5 2.5L10.25 14" />
    </>,
);

export const Database = glyph(
    'Database',
    <>
        <ellipse cx="8" cy="4" rx="5" ry="1.75" />
        <path d="M3 4v8c0 .97 2.24 1.75 5 1.75s5-.78 5-1.75V4M3 8c0 .97 2.24 1.75 5 1.75S13 8.97 13 8" />
    </>,
);

export const Backup = glyph(
    'Backup',
    <>
        <ellipse cx="7" cy="4" rx="4.5" ry="1.6" />
        <path d="M2.5 4v6.5c0 .88 2 1.6 4.5 1.6M11.5 4v2.5M2.5 7.25c0 .88 2 1.6 4.5 1.6" />
        <path d="M12 9v4.5M10.25 11.75L12 13.5l1.75-1.75" />
    </>,
);

export const Globe = glyph(
    'Globe',
    <>
        <circle cx="8" cy="8" r="5.75" />
        <path d="M2.25 8h11.5M8 2.25c1.6 1.6 2.4 3.5 2.4 5.75S9.6 12.15 8 13.75C6.4 12.15 5.6 10.25 5.6 8S6.4 3.85 8 2.25z" />
    </>,
);
export const Domain = Globe;

export const Certificate = glyph(
    'Certificate',
    <>
        <path d="M9.5 13.25H3.25c-.69 0-1.25-.56-1.25-1.25V3.75c0-.69.56-1.25 1.25-1.25h9.5c.69 0 1.25.56 1.25 1.25V7" />
        <path d="M4.5 5.5h7M4.5 8h3.5" />
        <circle cx="11.75" cy="10" r="1.75" />
        <path d="M10.75 11.5l-.5 2.5 1.5-.75 1.5.75-.5-2.5" />
    </>,
);

export const Lock = glyph(
    'Lock',
    <>
        <rect x="3" y="7" width="10" height="7" rx="1.5" />
        <path d="M5.25 7V5a2.75 2.75 0 0 1 5.5 0v2M8 10v1.25" />
    </>,
);

export const Firewall = glyph(
    'Firewall',
    <>
        <rect x="2" y="2.75" width="12" height="10.5" rx="1.5" />
        <path d="M2 6.25h12M2 9.75h12M6 2.75v3.5M10 6.25v3.5M6 9.75v3.5" />
    </>,
);

export const Env = glyph(
    'Env',
    <>
        <path d="M9.5 2H4.25C3.56 2 3 2.56 3 3.25v9.5c0 .69.56 1.25 1.25 1.25h7.5c.69 0 1.25-.56 1.25-1.25V5.5z" />
        <path d="M9.5 2v3.5H13M5.75 9h1.5M5.75 11.25h4.5M8.75 9h1.5" />
    </>,
);

export const Logs = glyph(
    'Logs',
    <>
        <path d="M2.5 3.5h11M2.5 6.5h8M2.5 9.5h11M2.5 12.5h6" />
    </>,
);

export const Terminal = glyph(
    'Terminal',
    <>
        <rect x="1.75" y="2.75" width="12.5" height="10.5" rx="1.8" />
        <path d="M4.5 6.5L6.5 8l-2 1.5M8 10h3" />
    </>,
);

export const Webhook = glyph(
    'Webhook',
    <>
        <path d="M6.5 5.25a2.25 2.25 0 1 1 3.4 1.95L11.5 10" />
        <path d="M4.25 8.25a2.25 2.25 0 1 0 2.5 3.75H10" />
        <path d="M11.5 12.5a2.25 2.25 0 1 0-.5-4.45" />
    </>,
);

export const Mail = glyph(
    'Mail',
    <>
        <rect x="1.75" y="3.25" width="12.5" height="9.5" rx="1.5" />
        <path d="M2.25 4l5.75 4.5L13.75 4" />
    </>,
);

export const MessageSquare = glyph(
    'MessageSquare',
    <path d="M2.5 3.75c0-.69.56-1.25 1.25-1.25h8.5c.69 0 1.25.56 1.25 1.25v6c0 .69-.56 1.25-1.25 1.25H6l-3.5 2.5z" />,
);

export const Send = glyph(
    'Send',
    <>
        <path d="M13.75 2.25L7 9M13.75 2.25L9.5 13.75 7 9 2.25 6.5z" />
    </>,
);

export const Hash = glyph('Hash', <path d="M3 6h10.5M2.5 10H13M6.5 2.5l-1 11M10.5 2.5l-1 11" />);

// ---------------------------------------------------------------- status

export const Check = glyph('Check', <path d="M3.5 8.5l3 3 6-7" />);

export const CircleCheck = glyph(
    'CircleCheck',
    <>
        <circle cx="8" cy="8" r="5.75" />
        <path d="M5.5 8.25l1.75 1.75 3.25-3.75" />
    </>,
);

export const CircleX = glyph(
    'CircleX',
    <>
        <circle cx="8" cy="8" r="5.75" />
        <path d="M6 6l4 4M10 6l-4 4" />
    </>,
);

export const CircleDashed = glyph(
    'CircleDashed',
    <path d="M6.6 2.42a5.75 5.75 0 0 1 2.8 0M11.7 3.6a5.75 5.75 0 0 1 1.65 2.25M13.6 9.4a5.75 5.75 0 0 1-1.4 2.5M9.4 13.58a5.75 5.75 0 0 1-2.8 0M4.3 12.4A5.75 5.75 0 0 1 2.65 10.15M2.4 6.6A5.75 5.75 0 0 1 3.8 4.1" />,
);

export const Alert = glyph(
    'Alert',
    <>
        <path d="M8 2.5l6 10.5H2z" />
        <path d="M8 6.75v2.75" />
        <circle cx="8" cy="11.25" r=".2" />
    </>,
);

export const Info = glyph(
    'Info',
    <>
        <circle cx="8" cy="8" r="5.75" />
        <path d="M8 7.25v3.5" />
        <circle cx="8" cy="5.25" r=".2" />
    </>,
);

export const Pulse = glyph('Pulse', <path d="M1.5 8.5h3l1.75-4 3.5 8 1.75-4h3" />);
export const Activity = Pulse;

export const Bolt = glyph('Bolt', <path d="M9 2L4 9h3.5L7 14l5-7H8.5z" />);

export const Loader = glyph(
    'Loader',
    <>
        <path d="M8 2.25a5.75 5.75 0 1 1-5.75 5.75" />
    </>,
);

export const Clock = glyph(
    'Clock',
    <>
        <circle cx="8" cy="8" r="5.75" />
        <path d="M8 5v3.25l2 1.25" />
    </>,
);

export const History = glyph(
    'History',
    <>
        <path d="M2.5 8a5.5 5.5 0 1 0 1.6-3.9" />
        <path d="M2.5 2.75V5.5h2.75M8 5.25V8l2 1.25" />
    </>,
);

// ---------------------------------------------------------------- actions

export const Rollback = glyph(
    'Rollback',
    <>
        <path d="M5.5 3.5L2.75 6.25 5.5 9" />
        <path d="M2.75 6.25h6.5a3.5 3.5 0 0 1 0 7h-3" />
    </>,
);

export const Restart = glyph(
    'Restart',
    <>
        <path d="M13 8a5 5 0 1 1-1.5-3.55" />
        <path d="M11.75 2v2.75H9" />
    </>,
);

export const Play = glyph('Play', <path d="M5 3.5v9l7-4.5z" />);

export const Stop = glyph('Stop', <rect x="4" y="4" width="8" height="8" rx="1.2" />);

export const Plus = glyph('Plus', <path d="M8 3.5v9M3.5 8h9" />);

export const Minus = glyph('Minus', <path d="M3.5 8h9" />);

export const X = glyph('X', <path d="M4.5 4.5l7 7M11.5 4.5l-7 7" />);

export const Search = glyph(
    'Search',
    <>
        <circle cx="7" cy="7" r="4.25" />
        <path d="M10.25 10.25l3.25 3.25" />
    </>,
);

export const Copy = glyph(
    'Copy',
    <>
        <rect x="5.5" y="5.5" width="8" height="8" rx="1.5" />
        <path d="M10.5 5.5V3.75c0-.69-.56-1.25-1.25-1.25h-5.5c-.69 0-1.25.56-1.25 1.25v5.5c0 .69.56 1.25 1.25 1.25H5.5" />
    </>,
);

export const Clipboard = glyph(
    'Clipboard',
    <>
        <path d="M5.5 3H4.25C3.56 3 3 3.56 3 4.25v8.5c0 .69.56 1.25 1.25 1.25h7.5c.69 0 1.25-.56 1.25-1.25v-8.5C13 3.56 12.44 3 11.75 3H10.5" />
        <rect x="5.5" y="2" width="5" height="2.25" rx=".8" />
    </>,
);

export const ExternalLink = glyph(
    'ExternalLink',
    <path d="M9 3h4v4M13 3L7.5 8.5M11.5 9.5v3c0 .55-.45 1-1 1h-6.5c-.55 0-1-.45-1-1V6c0-.55.45-1 1-1h3" />,
);

export const Download = glyph(
    'Download',
    <>
        <path d="M8 2.5v8M5 7.5l3 3 3-3" />
        <path d="M2.5 10.5v1.75c0 .69.56 1.25 1.25 1.25h8.5c.69 0 1.25-.56 1.25-1.25V10.5" />
    </>,
);

export const WrapText = glyph(
    'WrapText',
    <>
        <path d="M2.5 4h11M2.5 8h9a2 2 0 0 1 0 4H8.5M2.5 12h3" />
        <path d="M10 10.5L8.5 12l1.5 1.5" />
    </>,
);

export const CornerDownLeft = glyph(
    'CornerDownLeft',
    <>
        <path d="M13 3v4.5c0 1.1-.9 2-2 2H3" />
        <path d="M6 6.5l-3 3 3 3" />
    </>,
);

export const LogOut = glyph(
    'LogOut',
    <>
        <path d="M6 2.75H4c-.69 0-1.25.56-1.25 1.25v8c0 .69.56 1.25 1.25 1.25h2" />
        <path d="M10 5l3 3-3 3M13 8H6" />
    </>,
);

export const Menu = glyph('Menu', <path d="M2.5 5h11M2.5 11h11" />);

export const MoreHorizontal = glyph(
    'MoreHorizontal',
    <>
        <circle cx="4" cy="8" r=".6" />
        <circle cx="8" cy="8" r=".6" />
        <circle cx="12" cy="8" r=".6" />
    </>,
);
export const Dots = MoreHorizontal;

export const PanelLeftClose = glyph(
    'PanelLeftClose',
    <>
        <rect x="1.75" y="2.75" width="12.5" height="10.5" rx="1.8" />
        <path d="M6 2.75v10.5M10.5 6.5L9 8l1.5 1.5" />
    </>,
);

export const PanelLeftOpen = glyph(
    'PanelLeftOpen',
    <>
        <rect x="1.75" y="2.75" width="12.5" height="10.5" rx="1.8" />
        <path d="M6 2.75v10.5M9 6.5L10.5 8 9 9.5" />
    </>,
);

// ---------------------------------------------------------------- chevrons and arrows

export const ChevronDown = glyph('ChevronDown', <path d="M5.5 6.5L8 9l2.5-2.5" />);
export const ChevronUp = glyph('ChevronUp', <path d="M5.5 9.5L8 7l2.5 2.5" />);
export const ChevronRight = glyph('ChevronRight', <path d="M6.5 5.5L9 8l-2.5 2.5" />);
export const ChevronLeft = glyph('ChevronLeft', <path d="M9.5 5.5L7 8l2.5 2.5" />);
export const ChevronsUpDown = glyph('ChevronsUpDown', <path d="M5.5 6L8 3.5 10.5 6M5.5 10L8 12.5 10.5 10" />);
export const ArrowDown = glyph('ArrowDown', <path d="M8 3v10M4.5 9.5L8 13l3.5-3.5" />);
export const ArrowUp = glyph('ArrowUp', <path d="M8 13V3M4.5 6.5L8 3l3.5 3.5" />);
export const ArrowRight = glyph('ArrowRight', <path d="M3 8h10M9.5 4.5L13 8l-3.5 3.5" />);

// ---------------------------------------------------------------- theme

export const Sun = glyph(
    'Sun',
    <>
        <circle cx="8" cy="8" r="2.75" />
        <path d="M8 1.75v1.25M8 13v1.25M1.75 8H3M13 8h1.25M3.6 3.6l.9.9M11.5 11.5l.9.9M3.6 12.4l.9-.9M11.5 4.5l.9-.9" />
    </>,
);

export const Moon = glyph('Moon', <path d="M13.25 9.5A5.5 5.5 0 0 1 6.5 2.75a5.5 5.5 0 1 0 6.75 6.75z" />);

export const Monitor = glyph(
    'Monitor',
    <>
        <rect x="1.75" y="2.5" width="12.5" height="8.5" rx="1.5" />
        <path d="M5.5 13.75h5M8 11v2.75" />
    </>,
);

export const SunMoon = glyph(
    'SunMoon',
    <>
        <circle cx="8" cy="8" r="5.75" />
        <path d="M8 2.25v11.5A5.75 5.75 0 0 0 8 2.25z" fill="currentColor" stroke="none" />
    </>,
);

export const Cog = glyph(
    'Cog',
    <>
        <circle cx="8" cy="8" r="2" />
        <path d="M8 1.75v1.5M8 12.75v1.5M1.75 8h1.5M12.75 8h1.5M3.6 3.6l1.05 1.05M11.35 11.35l1.05 1.05M3.6 12.4l1.05-1.05M11.35 4.65l1.05-1.05" />
    </>,
);
export const Settings = Cog;

export const Home = Overview;
