import type { ColumnDef } from "@tanstack/react-table";

import { CategoryList } from "@flux/contracts";
import { Text } from "lucide-react";

import { DataTableColumnHeader } from "~/components/data-table/data-table-column-header";

type TData = CategoryList["items"][number];

export const categoryColumns: ColumnDef<TData>[] = [
  {
    accessorKey: "name",
    header: ({ column }) => <DataTableColumnHeader column={column} label="Name" />,
    cell: ({ row }) => {
      const name = row.original.name;
      const color = row.original.color;

      return (
        <div className="flex items-center gap-2">
          <div
            className="flex size-5 items-center justify-center rounded"
            style={{
              backgroundColor: color + "33",
            }}
          >
            <div className="h-2.5 w-2.5 rounded-full" style={{ backgroundColor: color }} />
          </div>

          <p className="font-medium capitalize">{name}</p>
        </div>
      );
    },
    meta: {
      label: "Name",
      placeholder: "Search categories...",
      variant: "text",
      icon: <Text />,
    },
    enableColumnFilter: true,
  },
  {
    accessorKey: "parent",
    header: ({ column }) => <DataTableColumnHeader column={column} label="Parent" />,
    cell: ({ row: { original } }) => (
      <div className="flex items-center gap-2">
        <div
          className="h-2.5 w-2.5 rounded-full"
          style={{ backgroundColor: original.parent?.color }}
        />
        {original.parent?.name}
      </div>
    ),
  },
  {
    accessorKey: "path",
    header: ({ column }) => <DataTableColumnHeader column={column} label="Path" />,
    cell: ({ row: { original } }) => <p className="line-clamp-1">{original.path}</p>,
  },
  {
    accessorKey: "description",
    header: ({ column }) => <DataTableColumnHeader column={column} label="Description" />,
    cell: ({ row: { original } }) => <p className="line-clamp-1">{original.description}</p>,
  },
];
