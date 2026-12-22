import { compareText } from '@/lib/format';
import type { PublicId } from '@/types/models';

export type Grouping = 'project' | 'server' | 'none';

export const groupingChoices = ['auto', 'project', 'server', 'none'] as const;

/** One closed or open line of a list, with the rows under it. */
export interface Group<T> {
    id: PublicId;
    name: string;
    items: T[];
}

/** The groups by name, so that none moves when something goes down. Their rows keep the order they came in. */
export function groupRows<T>(rows: T[], groupOf: (row: T) => [id: PublicId, name: string]): Group<T>[] {
    const groups = new Map<PublicId, Group<T>>();
    for (const row of rows) {
        const [id, name] = groupOf(row);
        const group = groups.get(id) ?? { id, name, items: [] };
        group.items.push(row);
        groups.set(id, group);
    }
    return [...groups.values()].sort((a, b) => compareText(a.name, b.name));
}

/** Whether these rows fall into two groups or more. */
export const several = <T>(rows: T[], of: (row: T) => unknown) => rows.some((row) => of(row) !== of(rows[0]));
