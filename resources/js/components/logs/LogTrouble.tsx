import { Button } from '@/components/Button';
import { EmptyState } from '@/components/EmptyState';
import { Play } from '@/components/icons';
import type { StreamState } from '@/lib/logStream';

/** Why the page has no log to show. `unread` is an older agent's server that gave no answer to one read. */
type Trouble = StreamState | 'unread';
type Step = 'again' | 'continue' | 'reload' | 'server' | 'list';

const itself = 'The panel asks again by itself. Nothing is lost: the log stays on the server.';

const troubles: Partial<Record<Trouble, { title: string; text: string; step: Step }>> = {
    reconnecting: {
        title: 'The panel cannot be reached',
        text: 'Your browser lost its connection to the panel. This page connects again by itself.',
        step: 'again',
    },
    silent: { title: 'The server does not answer', text: itself, step: 'server' },
    unreadable: {
        title: 'The server could not read this log',
        text: `It answered, but not with a log. ${itself}`,
        step: 'again',
    },
    unread: {
        title: 'The server gave no log',
        text: 'It does not answer, or its agent could not read the log. Nothing is lost: the log stays on the server.',
        step: 'again',
    },
    stopped: {
        title: 'The log has stopped',
        text: 'Nobody touched this page for 30 minutes.',
        step: 'continue',
    },
    'signed-out': { title: 'You are signed out', text: 'Sign in again to read this log.', step: 'reload' },
    access: {
        title: 'You can no longer read this log',
        text: 'Your role in the team has changed. An owner or admin can give the access back.',
        step: 'list',
    },
    agent: {
        title: 'Live logs need a newer agent',
        text: 'The page can still read this log, a few seconds later than live.',
        step: 'reload',
    },
    'limit-logs': {
        title: 'The panel cannot follow more logs',
        text: 'Too many different logs are open at the same time. Close another one first.',
        step: 'again',
    },
    'limit-person': {
        title: 'You have too many logs open',
        text: 'Close another one first. It may be in another tab.',
        step: 'again',
    },
};

/** Stands in place of a log that cannot be read: why, and the one thing to do. */
export function LogTrouble({
    state,
    place = 'site',
    server,
    busy = false,
    onAgain,
}: {
    state: Trouble;
    place?: 'site' | 'server';
    /** The page of the server, unless this is it. */
    server?: string;
    busy?: boolean;
    onAgain: () => void;
}) {
    const { title, text, step } = troubles[state] ?? {
        title: `This ${place} was removed`,
        text: 'Its log went with it.',
        step: 'list' as const,
    };
    const again = (label: string) => (
        <Button icon="restart" loading={busy} onClick={onAgain}>
            {label}
        </Button>
    );
    const steps: Record<Step, () => React.ReactNode> = {
        again: () => again('Try again'),
        continue: () => (
            <Button icon={Play} onClick={onAgain}>
                Continue
            </Button>
        ),
        reload: () => (
            <Button icon="restart" onClick={() => window.location.reload()}>
                Reload the page
            </Button>
        ),
        server: () =>
            server ? (
                <Button icon="server" href={server}>
                    See the server
                </Button>
            ) : (
                again('Try again')
            ),
        list: () => <Button href={`/${place}s`}>{place === 'site' ? 'All sites' : 'All servers'}</Button>,
    };
    return (
        <div role="alert">
            <EmptyState art="servers" title={title} action={steps[step]()}>
                {text}
            </EmptyState>
        </div>
    );
}
