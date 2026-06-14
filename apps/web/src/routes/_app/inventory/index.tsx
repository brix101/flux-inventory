import { createFileRoute, redirect } from "@tanstack/react-router";

import { PageHeader, PageHeaderHeading, PageHeaderDescription } from "~/components/page-header";

export const Route = createFileRoute("/_app/inventory/")({
  component: RouteComponent,
  beforeLoad: () => {
    throw redirect({
      to: "/inventory/products",
      replace: true,
    });
  },
});

function RouteComponent() {
  // INFO: for now redirect to /inventory/products, but we can add an inventory dashboard here later if needed
  return (
    <div>
      <PageHeader>
        <PageHeaderHeading>Inventory</PageHeaderHeading>
        <PageHeaderDescription>Manage your inventory here.</PageHeaderDescription>
      </PageHeader>
    </div>
  );
}
