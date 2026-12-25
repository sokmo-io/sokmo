import { Button } from './Button';

/** What a new try sends. `another` is the answer about `droplet`, which only looks like this server. */
export type Again = { another?: boolean; droplet?: number };

const answers = [
    { another: true, label: 'Create another', loading: 'Creating', variant: 'default' },
    { another: false, label: 'Use this droplet', loading: 'Looking', variant: 'primary' },
] as const;

/**
 * The two answers for a droplet that looks like this server, while Sokmo cannot tell. They name the droplet that
 * the page shows, because Sokmo may ask about another one by now.
 */
export function SimilarDroplet({
    droplet,
    busy,
    answer,
}: {
    droplet: number;
    busy: Again | null;
    answer: (again: Again) => void;
}) {
    return answers.map(({ another, label, loading, variant }) => (
        <Button
            key={label}
            variant={variant}
            disabled={busy !== null}
            loading={busy?.another === another}
            loadingText={loading}
            onClick={() => answer({ another, droplet })}
        >
            {label}
        </Button>
    ));
}
