/** Choosing a camera by typing its number. Returns whether the key was used. */
export function numberKeys(count: () => number, pick: (index: number) => void): (key: string) => boolean {
  let digits = "";
  let timer: ReturnType<typeof setTimeout> | undefined;
  return (key) => {
    if (!/^\d$/.test(key)) return false;
    clearTimeout(timer);
    digits += key;
    const done = () => {
      const index = Number(digits) - 1;
      digits = "";
      if (index >= 0 && index < count()) pick(index);
    };
    // 1 may be the beginning of 12, so wait for the rest when that is possible.
    if (Number(digits) * 10 > count()) done();
    else timer = setTimeout(done, 700);
    return true;
  };
}
