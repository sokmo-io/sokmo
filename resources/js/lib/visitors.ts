import type { PublicId } from '@/types/models';
import type { OwnPage, VisitorAnswer, VisitorChoice, VisitorQuestion } from '@/types/pages';

/** Both questions of a server, with the words that ask them. */
export const questions: Record<VisitorQuestion, { ask: string; about: string; standard: [string, string] }> = {
    address: {
        ask: 'Somebody opens the IP address',
        about: 'The number of this server, typed like a web address',
        standard: ['There is no site at this address', 'Check the address, or try again later.'],
    },
    domain: {
        ask: 'A domain points here, but no site has it',
        about: 'Often the domain comes first, and its site later',
        standard: ['No site here yet', 'This domain points to this server, but it is not connected to a site yet.'],
    },
};

export const both: VisitorQuestion[] = ['address', 'domain'];

export const otherQuestion = (question: VisitorQuestion): VisitorQuestion =>
    question === 'address' ? 'domain' : 'address';

/** An answer in the making. It keeps what belongs to the other choices, for the way back. */
export interface AnswerDraft {
    answer: VisitorChoice | null;
    site: PublicId | null;
    /** As somebody types it, without `https://`. */
    to: string;
    page: OwnPage | null;
}

/** What the server is asked for. */
export interface VisitorWish {
    answer: VisitorChoice;
    site?: PublicId | null;
    to?: string;
    title?: string;
    text?: string;
    logo?: string | null;
}

const withoutHttps = (to: string) => to.replace(/^https:\/\//i, '');

export function asDraft(saved: VisitorAnswer | null | undefined): AnswerDraft {
    return {
        answer: saved?.answer === 'unknown' ? null : (saved?.answer ?? null),
        site: saved?.site ?? null,
        to: withoutHttps(saved?.to ?? ''),
        page: saved?.page ?? null,
    };
}

/** The whole address. One that says http:// itself keeps it. */
export function fullAddress(to: string): string {
    const typed = to.trim();
    return typed === '' || /^[a-z][a-z0-9+.-]*:\/\//i.test(typed) ? typed : `https://${typed}`;
}

/** Only what belongs to the chosen answer. */
export function asWish(draft: AnswerDraft): VisitorWish {
    switch (draft.answer) {
        case 'site':
            return { answer: 'site', site: draft.site };
        case 'send':
            return { answer: 'send', to: fullAddress(draft.to) };
        case 'nothing':
            return { answer: 'nothing' };
        default:
            return { answer: 'page', ...draft.page };
    }
}

/** Whether nothing is missing for the chosen answer. The server checks the rest. */
export const isWhole = ({ answer, site, to }: AnswerDraft): boolean =>
    answer === 'site' ? site !== null : answer === 'send' ? to.trim() !== '' : answer !== null;

/** Whether visitors would get something else after saving. */
export const isChanged = (draft: AnswerDraft, saved: VisitorAnswer | null | undefined): boolean =>
    draft.answer !== null && (!saved || JSON.stringify(asWish(draft)) !== JSON.stringify(asWish(asDraft(saved))));

/** The version of a logo that the server has is this long. A new picture is much longer. */
const VERSION = 16;

/** Where the picture of a logo comes from. */
export const logoSource = (server: PublicId, logo: string): string =>
    logo.length === VERSION ? `/servers/${server}/visitors/logos/${logo}.png` : `data:image/png;base64,${logo}`;

/** The errors of one question, by field. */
export function errorsOf(errors: Record<string, string>, question: string): Record<string, string> {
    const start = `${question}.`;
    return Object.fromEntries(
        Object.entries(errors)
            .filter(([key]) => key.startsWith(start))
            .map(([key, why]) => [key.slice(start.length), why]),
    );
}
