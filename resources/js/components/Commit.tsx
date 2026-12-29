import { Ident } from '@/components/Ident';
import { cn } from '@/lib/cn';
import { commitLink } from '@/lib/commit';
import { shortSha } from '@/lib/format';

interface CommitProps {
    sha: string;
    repo?: string | null;
    /** A stretched row keeps the hash itself as part of the way to the deploy. */
    row?: boolean;
    href?: string;
    copyable?: boolean;
    className?: string;
}

export function Commit({ sha, repo, row, href, copyable = false, className }: CommitProps) {
    if (row || href)
        return <Ident kind="sha" value={sha} repo={repo} href={href} copyable={copyable} className={className} />;

    const link = commitLink(repo, sha);
    const shown = shortSha(sha);
    if (!link)
        return (
            <span className={cn('font-mono', className)} title={sha}>
                {shown}
            </span>
        );
    return (
        <a
            href={link.href}
            target="_blank"
            rel="noopener noreferrer"
            aria-label={link.name}
            title={sha}
            className={cn(
                'tap-compact inline-flex rounded-sm font-mono underline-offset-4 hover:text-accent-fg hover:underline',
                className,
            )}
        >
            {shown}
        </a>
    );
}

/** In a status sentence, link only commits known to the page. Never scan a log or a commit message. */
export function withCommits(text: string, repo: string | undefined, ...hashes: (string | null | undefined)[]) {
    if (!repo) return text;
    return text.split(/\b([0-9a-f]{7})\b/i).map((word, index) => {
        if (index % 2 === 0) return word;
        const sha = hashes.find((hash) => shortSha(hash) === word);
        return sha ? <Commit key={index} sha={sha} repo={repo} /> : word;
    });
}
