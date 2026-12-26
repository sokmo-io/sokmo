export interface LookFact {
    fact: string;
    value: string;
    owners: string[];
    example: string;
}
export function readLook(): LookFact[];
