import type { IconName } from './status';

/** A number beside a part of a place. Only for what somebody has to look at. */
export interface PartCount {
    value: number;
    tone: 'warn' | 'bad';
    /** Read after the number, such as "down". */
    words: string;
}

/** A page of a place, such as the updates of a server or the logs of a site. */
export interface PlacePart<Tab extends string = string> {
    tab: Tab;
    label: string;
    icon: IconName;
    href: string;
    /** What is on it, in a few words. */
    about: string;
    /** More words that a search finds it by. */
    finds?: string;
    count?: PartCount;
}
