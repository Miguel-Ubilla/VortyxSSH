import { getVersion } from '@tauri-apps/api/app';

// Version compiled into the binary: the workspace's, exactly what `vortyx --version` prints.
export const readAppVersion = (): Promise<string> => getVersion();
