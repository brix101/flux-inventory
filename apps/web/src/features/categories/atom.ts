import * as Atom from "effect/unstable/reactivity/Atom";

export const categorySheetAtom = Atom.make(false).pipe(Atom.keepAlive);
