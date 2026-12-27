import type { LookFact } from './look.mjs';

export interface View {
    name: string;
    width: number;
    height: number;
}
/** The browser of the check, as far as one page needs it. */
export interface Tab {
    send(method: string, params: { width?: number }): Promise<unknown>;
    evaluate(expression: string): Promise<unknown>;
}
export function lookAt(
    tab: Tab,
    page: { name: string; open?: string[] },
    options: { views: View[]; dialogs?: boolean; errors?: string[] },
): Promise<{
    looks: (LookFact & { page: string; state: string; view: string })[];
    problems: { page: string; state: string; view: string; detail: string }[];
}>;
export function lookWidths(views: View[], asked?: string[]): View[];
export function pagesToCheck<Page extends { name: string }>(
    all: Page[],
    options: { page?: string; look?: boolean; every?: boolean },
): Page[];
