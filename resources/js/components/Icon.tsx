import {
    Activity,
    Bell,
    BellOff,
    Bot,
    Cat,
    CircleCheck,
    CircleDashed,
    CircleX,
    Database,
    DatabaseBackup,
    FileCode,
    History,
    House,
    KeyRound,
    LoaderCircle,
    Lock,
    Rocket,
    RotateCcw,
    ScrollText,
    Server,
    Settings,
    Shield,
    Undo2,
    Users,
    Globe,
    type LucideIcon,
    type LucideProps,
} from 'lucide-react';

import { cn } from '@/lib/cn';
import type { IconName } from '@/lib/oyen';

/*
 * Line icons for navigation, buttons and lists (lucide, 1.75px strokes).
 * The IconName keys are the ones the pages already use; Oyen's own art is
 * kept for the logo, faces, empty states and the deploy story (Art.tsx).
 */

/** The GitHub mark (Octicons, MIT), drawn to lucide's 24px grid. */
function GitHubMark({ size = 16, className, ...rest }: LucideProps) {
    return (
        <svg
            width={size}
            height={size}
            viewBox="0 0 16 16"
            fill="currentColor"
            aria-hidden="true"
            focusable="false"
            className={className}
            {...rest}
        >
            <path d="M8 0c4.42 0 8 3.58 8 8a8.013 8.013 0 0 1-5.45 7.59c-.4.08-.55-.17-.55-.38 0-.27.01-1.13.01-2.2 0-.75-.25-1.23-.54-1.48 1.78-.2 3.65-.88 3.65-3.95 0-.88-.31-1.59-.82-2.15.08-.2.36-1.02-.08-2.12 0 0-.67-.22-2.2.82-.64-.18-1.32-.27-2-.27-.68 0-1.36.09-2 .27-1.53-1.03-2.2-.82-2.2-.82-.44 1.1-.16 1.92-.08 2.12-.51.56-.82 1.28-.82 2.15 0 3.06 1.86 3.75 3.64 3.95-.23.2-.44.55-.51 1.07-.46.21-1.61.55-2.33-.66-.15-.24-.6-.83-1.23-.82-.67.01-.27.38.01.53.34.19.73.9.82 1.13.16.45.68 1.31 2.69.94 0 .67.01 1.3.01 1.49 0 .21-.15.45-.55.38A7.995 7.995 0 0 1 0 8c0-4.42 3.58-8 8-8Z" />
        </svg>
    );
}

export const lineIcons: Record<IconName, LucideIcon | typeof GitHubMark> = {
    agent: Bot,
    audit: ScrollText,
    backup: DatabaseBackup,
    'badge-deploying': LoaderCircle,
    'badge-failed': CircleX,
    'badge-rolledback': Undo2,
    'badge-up': CircleCheck,
    database: Database,
    deploy: Rocket,
    env: FileCode,
    'face-curious': CircleDashed,
    'face-focused': LoaderCircle,
    'face-happy': CircleCheck,
    'face-proud': CircleCheck,
    'face-sad': CircleX,
    'face-shocked': CircleX,
    'face-sleepy': CircleCheck,
    'face-smug': Undo2,
    firewall: Shield,
    github: GitHubMark,
    health: Activity,
    home: House,
    history: History,
    https: Lock,
    'logo-head': Cat,
    'logo-moon': House,
    'logo-server': Server,
    logs: ScrollText,
    rollback: RotateCcw,
    server: Server,
    settings: Settings,
    site: Globe,
    'ssh-key': KeyRound,
    team: Users,
    'toast-success': Bell,
    'toast-failed': BellOff,
};

export type IconSource = IconName | LucideIcon;

interface IconProps extends Omit<LucideProps, 'ref' | 'name'> {
    name: IconSource;
    size?: number;
}

/** A line icon by name (or a lucide component). Hidden from screen readers unless given a label. */
export function Icon({ name, size = 16, strokeWidth = 1.75, className, ...rest }: IconProps) {
    const Component = typeof name === 'string' ? lineIcons[name] : name;
    return <Component size={size} strokeWidth={strokeWidth} className={cn('shrink-0', className)} {...rest} />;
}
