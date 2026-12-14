/** The order things happened in on this page: a list asked for, a change made, an answer received. A moment is
 * a count, not a clock reading. A browser may round its clock until two moments read the same, and only their
 * order is ever compared. */

let moments = 0;

/** The next moment, later than every one before it. */
export function nextMoment(): number {
    moments += 1;

    return moments;
}
