type Props = { word: string };

const say = <T extends Props>({ word }: T): string => `it says ${word}`;
export const label = say({ word: 'one' });
