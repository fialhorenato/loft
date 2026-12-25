import { useEffect, useState } from "react";
import { api, type GithubInfo } from "../lib/api";
import { errorText, useAction } from "../lib/useAction";
import { reposList } from "./lists";
import { reloadInfo } from "./useOffered";

/** Every project's GitHub numbers (pull requests, issues, stars), by project name, read on mount. */
export function useGithubInfo() {
  const [gh, setGh] = useState<Record<string, GithubInfo>>({});
  const [loading, setLoading] = useState(true);
  const [failed, setFailed] = useState<string | null>(null);
  const load = (refresh: boolean) => {
    setLoading(true);
    setFailed(null);
    return api
      .github(refresh)
      .then(setGh)
      .catch((e) => setFailed(errorText(e)))
      .finally(() => setLoading(false));
  };
  useEffect(() => {
    load(false);
    // Whether a GitHub token is set can have changed in Settings since it was read.
    reloadInfo();
  }, []);
  return { gh, loading, failed, load };
}

/** The Refresh button: reads the projects folder and GitHub again. */
export function useRefresh(github: ReturnType<typeof useGithubInfo>) {
  const refreshing = useAction();
  const refresh = () =>
    refreshing.run(async () => {
      // Read here, not through the list's reload, which keeps the old list on a failure: run() shows the error.
      const rs = await api.repos(true);
      await reposList.reload(async () => rs);
      github.load(true);
    });
  return { refreshing, refresh };
}
