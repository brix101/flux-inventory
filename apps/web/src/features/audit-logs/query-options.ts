import { queryOptions } from "@tanstack/react-query";

import { HttpApiService } from "~/lib/api-client";

export const auditLogListQueryOptions = (entity: string, id: string) => {
  return queryOptions({
    queryKey: ["audit-logs", entity, id],
    queryFn: HttpApiService.query("auditLogs", "list", { params: { entity }, query: { id } }),
  });
};
