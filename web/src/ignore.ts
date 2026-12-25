/** Saves that something is never at a place. */

import { getAreas, type Ignored } from "./api.ts";
import { changeCamera } from "./setup.ts";

export async function ignoreThere(camera: string, { objects, area }: Ignored): Promise<void> {
  const { ignore } = await getAreas(camera);
  await changeCamera(camera, { detect: { ignore: [...ignore, { objects, area }] } });
}
