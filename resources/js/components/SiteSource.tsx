import { ActionBar } from '@/components/ActionBar';
import { useCallback, useEffect, useRef, useState } from 'react';
import { CopyButton } from '@/components/Actions';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { TextInput } from '@/components/Field';
import { Time } from '@/components/Time';
import { checkDomain } from '@/lib/validate';
import rust from '../../../ops/github-actions/deploy-rust.yml?raw';
import go from '../../../ops/github-actions/deploy-go.yml?raw';

export interface Repository {
    full_name: string;
    private: boolean;
    pushed_at: string | null;
    default_branch: string;
}

interface Catalog {
    repositories: Repository[];
    settings_url: string;
}

export interface Detection {
    runtime: 'go' | 'rust' | null;
    binary: string | null;
    go_command: string | null;
    workflow: boolean | null;
}

interface Answer {
    addresses: string[];
    status: 'matches' | 'elsewhere' | 'missing';
    name: string;
    record_type: 'A' | 'AAAA';
    value: string;
}

export function useLookup<T>(path: string | null, delay = 0) {
    const [attempt, setAttempt] = useState(0);
    const [answer, setAnswer] = useState<{ path: string; attempt: number; data?: T; error?: number }>();
    useEffect(() => {
        if (!path) return;
        const controller = new AbortController();
        const timer = window.setTimeout(async () => {
            try {
                const response = await fetch('/sites/create/' + path, {
                    headers: { Accept: 'application/json' },
                    signal: controller.signal,
                    cache: 'no-store',
                });
                if (controller.signal.aborted) return;
                if (!response.ok) {
                    setAnswer({ path, attempt, error: response.status });
                    return;
                }
                const data = (await response.json()) as T;
                if (!controller.signal.aborted) setAnswer({ path, attempt, data });
            } catch {
                if (!controller.signal.aborted) setAnswer({ path, attempt, error: 503 });
            }
        }, delay);
        return () => {
            window.clearTimeout(timer);
            controller.abort();
        };
    }, [path, delay, attempt]);
    const current = answer?.path === path && answer?.attempt === attempt ? answer : undefined;
    return {
        data: current?.data,
        error: current?.error,
        loading: !!path && !current,
        retry: useCallback(() => setAttempt((n) => n + 1), []),
    };
}

export function GitHubError({ status, retry }: { status: number; retry: () => void }) {
    return (
        <div role="alert" className="flex flex-wrap items-center gap-2 text-xs text-fg-muted">
            {status === 429
                ? 'GitHub limited access. Try again in a few minutes.'
                : status === 409 || status === 404
                  ? 'Check your GitHub connection and repository access.'
                  : 'Couldn’t reach GitHub.'}
            <Button variant="default" size="sm" onClick={retry}>
                Try again
            </Button>
            <Button size="sm" href="/settings/github" variant="invisible">
                GitHub settings
            </Button>
        </div>
    );
}

export function RepositoryPicker({ choose }: { choose: (repo: Repository) => void }) {
    const [search, setSearch] = useState('');
    const [refresh, setRefresh] = useState(false);
    const visited = useRef(false);
    const { data, error, loading, retry } = useLookup<Catalog>(refresh ? 'repositories?refresh=true' : 'repositories');
    useEffect(() => {
        function returned() {
            if (!visited.current || document.hidden) return;
            visited.current = false;
            setRefresh(true);
            retry();
        }
        window.addEventListener('focus', returned);
        document.addEventListener('visibilitychange', returned);
        return () => {
            window.removeEventListener('focus', returned);
            document.removeEventListener('visibilitychange', returned);
        };
    }, [retry]);
    const matches = data?.repositories.filter((repo) =>
        repo.full_name.toLowerCase().includes(search.trim().toLowerCase()),
    );
    return (
        <Card className="min-w-0">
            <CardHeader title="Choose a repository" icon="github" />
            <div className="flex flex-col gap-3 border-t border-line p-4 text-xs text-fg-muted">
                <TextInput
                    type="search"
                    aria-label="Search repositories"
                    placeholder="Search repositories"
                    value={search}
                    onChange={(e) => setSearch(e.target.value)}
                />
                {loading && (
                    // Row-shaped placeholders while GitHub answers; the text stays for screen readers.
                    <div role="status" className="flex flex-col gap-2">
                        <span className="sr-only">Loading repositories…</span>
                        {[0, 1, 2].map((row) => (
                            <span
                                key={row}
                                aria-hidden="true"
                                className="h-11 animate-pulse rounded-md border border-line bg-subtle motion-reduce:animate-none"
                                style={{ animationDelay: `${row * 120}ms` }}
                            />
                        ))}
                    </div>
                )}
                {error && (
                    <GitHubError
                        status={error}
                        retry={() => {
                            setRefresh(true);
                            retry();
                        }}
                    />
                )}
                {matches && <RepositoryRows repositories={matches} choose={choose} />}
                {data && (
                    <p>
                        Repository missing?{' '}
                        <a
                            className="text-fg underline underline-offset-2"
                            href={data.settings_url}
                            target="_blank"
                            rel="noreferrer"
                            onClick={() => {
                                visited.current = true;
                            }}
                        >
                            Choose repositories on GitHub
                        </a>
                    </p>
                )}
            </div>
        </Card>
    );
}

export function RepositoryRows({
    repositories,
    choose,
}: {
    repositories: Repository[];
    choose: (repo: Repository) => void;
}) {
    const [limit, setLimit] = useState(30);
    if (!repositories.length) return <p role="status">No matching repositories.</p>;
    return (
        <div className="max-h-96 divide-y divide-line overflow-y-auto rounded-lg border border-line">
            {repositories.slice(0, limit).map((repo) => (
                <button
                    key={repo.full_name}
                    type="button"
                    onClick={() => choose(repo)}
                    className="flex w-full flex-wrap items-center gap-2 px-3 py-3 text-left hover:bg-hover focus-visible:bg-hover"
                >
                    <span className="font-mono text-fg [overflow-wrap:anywhere]">{repo.full_name}</span>
                    {repo.private && (
                        <span className="rounded-full border border-line-strong px-1.5 text-[11px]">Private</span>
                    )}
                    <Time at={repo.pushed_at} prefix="Pushed " fallback="No pushes yet" className="ml-auto" />
                </button>
            ))}
            {repositories.length > limit && (
                <Button variant="invisible" className="w-full" onClick={() => setLimit((n) => n + 30)}>
                    Show more
                </Button>
            )}
        </div>
    );
}

export function temporaryAddress(ip: string) {
    return ip.replace(/[.:]/g, '-') + '.sslip.io';
}

export function DnsHelp({
    server,
    domain,
    ip,
    fill,
}: {
    server: string;
    domain: string;
    ip: string;
    fill: (domain: string) => void;
}) {
    const query = server && !checkDomain(domain) ? 'dns?' + new URLSearchParams({ server_id: server, domain }) : null;
    const { data, error, retry, loading } = useLookup<Answer>(query, 450);
    useEffect(() => {
        if (!query) return;
        window.addEventListener('focus', retry);
        return () => window.removeEventListener('focus', retry);
    }, [query, retry]);
    if (!server) return null;
    return (
        <div className="flex flex-col items-start gap-2 text-xs text-fg-muted">
            <div role="status" className="w-full [overflow-wrap:anywhere]">
                {loading && 'Checking DNS…'}
                {error && (
                    <>
                        Couldn’t check DNS.
                        <RecordToAdd name={domain} value={ip} record_type={ip.includes(':') ? 'AAAA' : 'A'} />
                    </>
                )}
                {data && <DnsAnswer answer={data} />}
            </div>
            <div className="flex w-full flex-wrap justify-end gap-2">
                {ip && domain !== temporaryAddress(ip) && (
                    <Button variant="default" size="sm" onClick={() => fill(temporaryAddress(ip))}>
                        Use a temporary address
                    </Button>
                )}
                {(error || data) && (
                    <Button size="sm" variant="invisible" onClick={retry}>
                        Check again
                    </Button>
                )}
            </div>
        </div>
    );
}

export function DnsAnswer({ answer }: { answer: Answer }) {
    if (answer.status === 'matches')
        return (
            <>
                <span className="text-success-fg">Points to {answer.value}</span>
                <RecordToAdd {...answer} />
            </>
        );

    return (
        <>
            <p>
                {answer.status === 'missing'
                    ? 'No record yet'
                    : 'Points elsewhere (' + answer.addresses.join(', ') + ')'}
            </p>
            <RecordToAdd {...answer} />
        </>
    );
}

function RecordToAdd(answer: Pick<Answer, 'record_type' | 'name' | 'value'>) {
    const record = [answer.record_type, answer.name, answer.value].join(' ');
    return (
        <div className="mt-2 flex flex-wrap items-center gap-3 rounded-md border border-line bg-sunken p-3">
            {[
                ['Type', answer.record_type],
                ['Name', answer.name],
                ['Value', answer.value],
            ].map(([label, value]) => (
                <div key={label} className="min-w-0">
                    <div>{label}</div>
                    <code className="text-fg">{value}</code>
                </div>
            ))}
            <CopyButton className="ml-auto" value={record} />
        </div>
    );
}

interface Build {
    repository: string;
    branch: string;
    runtime: 'rust' | 'go';
    binary_name: string;
    command?: string | null;
}

export function workflowFile({ runtime, branch, binary_name, command }: Build) {
    if (!/^[a-zA-Z0-9._/-]{1,200}$/.test(branch) || !/^[a-zA-Z0-9_][a-zA-Z0-9_-]{0,63}$/.test(binary_name)) return '';
    const file = runtime === 'rust' ? rust : go;
    const release = file
        .replace('branches: [main]', "branches: ['" + branch + "']")
        .replace(/BINARY_NAME: (example-app|app)\n/, "BINARY_NAME: '" + binary_name + "'\n");
    return runtime === 'go' && command && /^[a-zA-Z0-9_-]+$/.test(command)
        ? release.replace(
              'go build -trimpath -o "$BINARY_NAME" .',
              'go build -trimpath -o "$BINARY_NAME" ./cmd/' + command,
          )
        : release;
}

export function WorkflowHelp(props: Build) {
    const file = workflowFile(props);
    const url =
        'https://github.com/' + props.repository + '/new/' + props.branch + '?filename=.github/workflows/sokmo.yml';
    return (
        <Card as="section">
            <CardHeader icon="github" title="This repo needs a build workflow" />
            <div className="flex flex-col gap-3 border-t border-line p-4 text-[12.5px] leading-relaxed text-fg-muted">
                <p>You can create the site now. The first deploy waits for a build.</p>
                {file ? (
                    <>
                        <p>
                            Copy this file and commit it to{' '}
                            <code className="text-fg [overflow-wrap:anywhere]">{props.branch}</code> on GitHub.
                        </p>
                        <ActionBar>
                            <CopyButton value={file} />
                            <Button external newTab href={url}>
                                Open on GitHub
                            </Button>
                        </ActionBar>
                        <details>
                            <summary className="cursor-pointer font-mono text-xs text-fg">
                                .github/workflows/sokmo.yml
                            </summary>
                            <pre className="mt-2 max-h-80 overflow-auto rounded-md bg-sunken p-3 text-xs">{file}</pre>
                        </details>
                    </>
                ) : (
                    <p>Check the binary name and branch to get the workflow file.</p>
                )}
            </div>
        </Card>
    );
}
