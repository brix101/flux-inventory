import { useSuspenseQuery } from "@tanstack/react-query";
import { differenceInMinutes, format, formatDistanceToNowStrict, isToday, isValid } from "date-fns";
import { Fragment, Suspense } from "react";

import { Avatar, AvatarFallback } from "~/components/ui/avatar";
import { ScrollArea } from "~/components/ui/scroll-area";
import { Skeleton } from "~/components/ui/skeleton";
import { auditLogListQueryOptions } from "~/features/audit-logs";

interface ActivityLogsProps {
  name: string;
  id: string;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function formatDate(value: Date | string) {
  const date = value instanceof Date ? value : new Date(value);
  if (!isValid(date)) {
    return "-";
  }

  if (isToday(date)) {
    const minutesDiff = differenceInMinutes(new Date(), date);

    if (minutesDiff <= 0) {
      return "now";
    }

    if (minutesDiff < 60) {
      const distance = formatDistanceToNowStrict(date, { addSuffix: true, unit: "minute" });
      return distance.replace(" minutes ago", " min ago").replace(" minute ago", " min ago");
    }

    return format(date, "p");
  }

  return format(date, "MMM d, yyyy");
}

function getInitials(name?: string | null) {
  if (!name) return "?";

  return name
    .split(" ")
    .filter(Boolean)
    .slice(0, 2)
    .map((part) => part[0]?.toUpperCase() ?? "")
    .join("");
}

function stringifyValue(value: unknown) {
  if (value === null) return "-";
  if (typeof value === "string") return value;
  if (typeof value === "number" || typeof value === "boolean") return String(value);
  return JSON.stringify(value);
}

function getChangedFields(oldValue: unknown, newValue: unknown) {
  if (!isRecord(oldValue) || !isRecord(newValue)) {
    return [] as Array<{ field: string; before: string; after: string }>;
  }

  const keys = new Set([...Object.keys(oldValue), ...Object.keys(newValue)]);
  const changes: Array<{ field: string; before: string; after: string }> = [];

  for (const key of keys) {
    const before = oldValue[key];
    const after = newValue[key];
    if (JSON.stringify(before) !== JSON.stringify(after)) {
      changes.push({
        field: key,
        before: stringifyValue(before),
        after: stringifyValue(after),
      });
    }
  }

  return changes;
}

function getEntityLabel(entity: string) {
  const singular = entity.endsWith("s") ? entity.slice(0, -1) : entity;
  return singular
    .replace(/[_-]/g, " ")
    .split(" ")
    .filter(Boolean)
    .map((part) => part[0]?.toUpperCase() + part.slice(1))
    .join(" ");
}

function getActionMessage(action: "INSERT" | "UPDATE" | "DELETE", entity: string) {
  const label = getEntityLabel(entity);

  switch (action) {
    case "INSERT":
      return `${label} Created`;
    case "UPDATE":
      return `${label} Updated`;
    case "DELETE":
      return `${label} Deleted`;
    default:
      return `${label} Updated`;
  }
}

function getDateGroupKey(value: Date | string) {
  const date = value instanceof Date ? value : new Date(value);
  if (!isValid(date)) return "unknown";
  return format(date, "yyyy-MM-dd");
}

function getDateGroupLabel(value: Date | string) {
  const date = value instanceof Date ? value : new Date(value);
  if (!isValid(date)) return "Unknown date";
  if (isToday(date)) return "Today";
  return format(date, "MMMM d, yyyy");
}

function ActivityLogsSkeleton() {
  const skeletonRows = Array.from({ length: 2 }, (_, i) => `skeleton-${i + 1}`);

  return (
    <ScrollArea className="h-140">
      <ul>
        <li className="bg-background sticky top-0 z-10 px-4 py-2">
          <div className="text-muted-foreground flex items-center gap-3 text-xs font-medium">
            <span className="bg-border h-px flex-1" />
            <Skeleton className="h-3 w-12" />
            <span className="bg-border h-px flex-1" />
          </div>
        </li>
        {skeletonRows.map((rowId) => (
          <li key={rowId} className="space-y-2 p-4">
            <div className="flex items-start gap-3">
              <Skeleton className="mt-0.5 size-8 rounded-full" />
              <div className="w-full space-y-2">
                <div className="flex items-center gap-2">
                  <Skeleton className="h-4 w-28" />
                  <Skeleton className="h-3 w-12" />
                </div>
                <Skeleton className="h-3 w-40" />
              </div>
            </div>
          </li>
        ))}
      </ul>
    </ScrollArea>
  );
}

export function ActivityLogsContainer({ name, id }: ActivityLogsProps) {
  const { data } = useSuspenseQuery(auditLogListQueryOptions(name, id));

  return (
    <ScrollArea className="h-full">
      <ul>
        {data.map((log, index) => {
          const changes = getChangedFields(log.oldValue, log.newValue);
          const currentGroupKey = getDateGroupKey(log.createdAt);
          const previousGroupKey =
            index > 0 ? getDateGroupKey(data[index - 1]?.createdAt ?? "") : null;
          const showDateSeparator = index === 0 || currentGroupKey !== previousGroupKey;

          return (
            <Fragment key={log.id}>
              {showDateSeparator ? (
                <li className="bg-background sticky top-0 z-10 px-4 py-2">
                  <div className="text-muted-foreground flex items-center gap-3 text-xs font-medium">
                    <span className="bg-border h-px flex-1" />
                    <span>{getDateGroupLabel(log.createdAt)}</span>
                    <span className="bg-border h-px flex-1" />
                  </div>
                </li>
              ) : null}
              <li className="space-y-2 p-4">
                <div className="flex items-start justify-between gap-3">
                  <div className="flex items-start gap-3">
                    <Avatar className="mt-0.5">
                      <AvatarFallback>{getInitials(log.user?.name)}</AvatarFallback>
                    </Avatar>
                    <div className="space-y-1">
                      <div className="flex items-center gap-2">
                        <p className="text-sm leading-none font-medium">
                          {log.user?.name ?? "System"}
                        </p>
                        <p className="text-muted-foreground text-xs">{formatDate(log.createdAt)}</p>
                      </div>
                      <p className="text-muted-foreground text-xs font-medium">
                        {getActionMessage(log.action, name)}
                      </p>
                    </div>
                  </div>
                </div>

                {log.action === "UPDATE" && changes.length > 0 ? (
                  <ul className="text-muted-foreground list-disc space-y-1 pl-5 text-xs">
                    {changes.map((change) => (
                      <li key={change.field}>
                        <span className="font-mono">{change.field}: </span> {change.before} -&gt;{" "}
                        {change.after}
                      </li>
                    ))}
                  </ul>
                ) : null}
              </li>
            </Fragment>
          );
        })}
      </ul>
    </ScrollArea>
  );
}

export function ActivityLogs(props: ActivityLogsProps) {
  return (
    <Suspense fallback={<ActivityLogsSkeleton />}>
      <ActivityLogsContainer {...props} />
    </Suspense>
  );
}
