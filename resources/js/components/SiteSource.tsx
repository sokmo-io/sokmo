import { panelJson, responseStatus } from '@/lib/panelHttp';
import { ActionBar } from '@/components/ActionBar';
import { useCallback, useEffect, useRef, useState } from 'react';
import { CopyButton } from '@/components/Actions';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { TextInput } from '@/components/Field';
import { Skeleton } from '@/components/Skeleton';
import { Time } from '@/components/Time';
import { cn } from '@/lib/cn';
import type { PackageManager } from '@/lib/findings';
import { formatList } from '@/lib/format';
import { checkDomain } from '@/lib/validate';
import type { DnsFacts } from '@/types/models';
import type { Runtime } from '@/types/models';
import rust from '../../../ops/github-actions/deploy-rust.yml?raw';
import go from '../../../ops/github-actions/deploy-go.yml?raw';
import php from '../../../ops/github-actions/deploy-php.yml?raw';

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

export interface Answer extends DnsFacts {
    status: 'matches' | 'elsewhere' | 'missing';
}

/** Asks the panel for facts from outside. A path without a `/` in front belongs to the create page. */
export function useLookup<T>(path: string | null, delay = 0) {
    const [attempt, setAttempt] = useState(0);
    const [answer, setAnswer] = useState<{ path: string; attempt: number; data?: T; error?: number }>();
    useEffect(() => {
        if (!path) return;
        const controller = new AbortController();
        const timer = window.setTimeout(async () => {
            try {
                const data = await panelJson<T>({
                    method: 'get',
                    url: path.startsWith('/') ? path : '/sites/create/' + path,
                    signal: controller.signal,
                });
                if (!controller.signal.aborted) setAnswer({ path, attempt, data });
            } catch (error) {
                if (!controller.signal.aborted) setAnswer({ path, attempt, error: responseStatus(error) ?? 503 });
            }
        }, delay);
        return () => {
            window.clearTimeout(timer);
            controller.abort();
        };
    }, [path, delay, attempt]);
    const last = answer?.path === path ? answer : undefined;
    const current = last?.attempt === attempt ? last : undefined;
    return {
        // The last answer to the same question stays while it is asked again.
        data: last?.data,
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
            <Button size="sm" href="/github" variant="invisible">
                GitHub connection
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
    // A refresh asks at another address, so the list on screen is kept here.
    const [shown, setShown] = useState(data);
    if (data && data !== shown) setShown(data);
    const matches = shown?.repositories.filter((repo) =>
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
                {loading && !shown && <RepositoriesLoading />}
                {error && (
                    <GitHubError
                        status={error}
                        retry={() => {
                            setRefresh(true);
                            retry();
                        }}
                    />
                )}
                {matches && (
                    <div aria-busy={loading || undefined}>
                        <RepositoryRows repositories={matches} choose={choose} />
                    </div>
                )}
                {shown && (
                    <p>
                        Repository missing?{' '}
                        <a
                            className="text-fg underline underline-offset-2"
                            href={shown.settings_url}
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

const repositoryList = 'max-h-96 divide-y divide-line rounded-lg border border-line';

/** As many rows as fit in the list, and the line under it. */
function RepositoriesLoading() {
    return (
        <>
            <div role="status" className={cn(repositoryList, 'overflow-hidden')}>
                <span className="sr-only">Loading repositories…</span>
                {Array.from({ length: 10 }, (_, row) => (
                    <div key={row} className="flex items-center gap-2 px-3 py-3 pointer-coarse:min-h-11">
                        <span className="font-mono">
                            <Skeleton className={row % 3 === 1 ? 'w-28' : 'w-40'} />
                        </span>
                        <Skeleton className="ml-auto w-20" />
                    </div>
                ))}
            </div>
            <p className="flex items-center pointer-coarse:min-h-11">
                <Skeleton className="w-64" />
            </p>
        </>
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
        <div className={cn(repositoryList, 'overflow-y-auto')}>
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

/** A name that points to the server without any DNS record. The site's name keeps two sites apart. */
export function temporaryAddress(name: string, ip: string) {
    return `${name}.${ip.replace(/[.:]/g, '-')}.sslip.io`;
}

export function DnsHelp({
    server,
    domain,
    ip,
    temporary,
    fill,
}: {
    server: string;
    domain: string;
    ip: string;
    temporary: string | null;
    fill: (domain: string) => void;
}) {
    const query = server && !checkDomain(domain) ? 'dns?' + new URLSearchParams({ server_id: server, domain }) : null;
    const { data, error, retry, loading } = useLookup<Answer>(query, 450);
    useEffect(() => {
        if (!query) return;
        window.addEventListener('focus', retry);
        return () => window.removeEventListener('focus', retry);
    }, [query, retry]);
    if (!server) return <p className="text-xs text-fg-muted">Pick a server to see the DNS record to add.</p>;
    return (
        <div className="flex flex-col items-start gap-2 text-xs text-fg-muted">
            <div role="status" className="w-full [overflow-wrap:anywhere] empty:hidden">
                {loading && !data && 'Checking DNS…'}
                {error && (
                    <>
                        Couldn’t check DNS.
                        <RecordsToAdd
                            name={domain}
                            records={[
                                {
                                    record_type: ip.includes(':') ? 'AAAA' : 'A',
                                    value: ip,
                                    optional: false,
                                    found: false,
                                },
                            ]}
                        />
                    </>
                )}
                {data && <DnsAnswer answer={data} />}
            </div>
            <div className="flex w-full flex-wrap items-center gap-2 empty:hidden">
                {!domain && <span>No domain yet? Start with one that works right away.</span>}
                {temporary && domain !== temporary && (
                    <Button variant="default" size="sm" onClick={() => fill(temporary)}>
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
                <span className="text-success-fg">Points to {formatList(answer.addresses)}</span>
                <RecordsToAdd {...answer} />
            </>
        );

    return (
        <>
            <p>{answer.status === 'missing' ? 'No record yet' : answer.advice}</p>
            <RecordsToAdd {...answer} />
        </>
    );
}

/** The DNS records as they have to be typed. */
export function RecordsToAdd({ name, records }: Pick<Answer, 'name' | 'records'>) {
    return (
        <ul className="@container mt-2 divide-y divide-line rounded-md border border-line bg-sunken">
            {records.map(({ record_type, value, optional, found }) => (
                <li key={value} className="relative flex items-start gap-3 p-3">
                    <div className="flex min-w-0 flex-1 flex-wrap gap-x-3 gap-y-2">
                        {[
                            ['Type', record_type],
                            ['Name', name],
                            ['Value', value],
                        ].map(([label, text]) => (
                            <div
                                key={label}
                                className={label === 'Type' ? 'w-8 shrink-0 @max-[26rem]:w-full' : 'min-w-0'}
                            >
                                <div>{label}</div>
                                <code className="text-fg [overflow-wrap:anywhere]">{text}</code>
                            </div>
                        ))}
                        {records.length > 1 && (found || optional) && (
                            <p className="w-full">
                                {found
                                    ? 'This record is there already.'
                                    : `Optional. It lets visitors with ${record_type === 'AAAA' ? 'IPv6' : 'IPv4'} connect directly.`}
                            </p>
                        )}
                    </div>
                    {/* In a narrow card only the icon, beside the type, so an address has the whole line. */}
                    <div className="shrink-0 @max-[26rem]:absolute @max-[26rem]:top-3 @max-[26rem]:right-3">
                        <CopyButton
                            className="@max-[26rem]:[&_.trim-text]:hidden"
                            value={[record_type, name, value].join(' ')}
                            aria-label={`Copy the ${record_type} record`}
                        />
                    </div>
                </li>
            ))}
        </ul>
    );
}

interface Build {
    repository: string;
    branch: string;
    runtime: Runtime;
    binary_name: string;
    /** Only for Laravel PHP. */
    php_version?: string | null;
    command?: string | null;
    /** What the app installs its frontend with. The file uses npm. Null: it has no package.json. */
    packages?: PackageManager | null;
}

/** The steps that only an app with a package.json needs. */
const nodeSteps = /            - uses: actions\/setup-node@[\s\S]*?(?=            - name: Check the build)/;

export function workflowFile({ runtime, branch, binary_name, php_version, command, packages }: Build) {
    if (!/^[a-zA-Z0-9._/-]{1,200}$/.test(branch)) return '';
    if (runtime === 'php') {
        if (!/^\d\.\d$/.test(php_version ?? '')) return '';
        const file = php
            .replace('branches: [main]', "branches: ['" + branch + "']")
            .replace(/PHP_VERSION: '[\d.]+'/, `PHP_VERSION: '${php_version}'`);
        return packages === null ? file.replace(nodeSteps, '').replace(/ *NPM_BUILD_SCRIPT: build\n/, '') : file;
    }
    if (!/^[a-zA-Z0-9_][a-zA-Z0-9_-]{0,63}$/.test(binary_name)) return '';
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
                        {props.packages && props.packages !== 'npm' && (
                            <p>
                                It builds with npm and your app uses {props.packages}: change the npm lines before you
                                commit.
                            </p>
                        )}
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
                    <p>
                        Check the {props.runtime === 'php' ? 'PHP version' : 'binary name'} and branch to get the
                        workflow file.
                    </p>
                )}
            </div>
        </Card>
    );
}
