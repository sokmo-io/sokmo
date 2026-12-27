import { useState } from 'react';

import { useLookup } from '@/components/SiteSource';
import type { Detection } from '@/lib/findings';

/** The branches of a repository, and what Sokmo finds in one of them, or in one folder of it. */
export function useRepositoryReading(repository: string, branch: string) {
    const [chosenFolder, setChosenFolder] = useState<string | null>(null);
    /** The place in the repository that a person describes without Sokmo. */
    const [byHandAt, setByHandAt] = useState<string | null>(null);
    const branches = useLookup<{ branches: string[] }>(
        repository ? 'branches?' + new URLSearchParams({ repository }) : null,
    );
    const top = useLookup<Detection>(
        repository && branch ? 'source?' + new URLSearchParams({ repository, branch }) : null,
    );
    const apps = top.data?.apps;
    const laravelApps = apps?.list.filter((app) => app.kind) ?? [];
    // Another branch keeps the folder when it has it too.
    const folder =
        (laravelApps.find((app) => app.folder === chosenFolder) ?? (laravelApps.length === 1 ? laravelApps[0] : null))
            ?.folder ?? null;
    const inside = useLookup<Detection>(
        folder ? 'source?' + new URLSearchParams({ repository, branch, folder }) : null,
    );
    const source = folder ? inside : top;
    const place = [repository, branch, folder].join('\n');
    const byHand = byHandAt === place;
    const project = source.data?.project;
    return {
        branches,
        hasBranch: branches.data?.branches.includes(branch),
        apps,
        laravelApps,
        retryApps: top.retry,
        folder,
        chooseFolder: setChosenFolder,
        source,
        project,
        // Cargo.toml alone does not make a Laravel app: then a person says what it is.
        runtime: project && !project.kind.value ? null : (source.data?.runtime ?? null),
        place,
        byHand,
        fillInByHand: () => setByHandAt(place),
        waiting: source.loading && !source.data && !byHand,
        startAgain: () => {
            setByHandAt(null);
            setChosenFolder(null);
        },
    };
}

export type RepositoryReading = ReturnType<typeof useRepositoryReading>;
