import { createFileRoute, Link } from "@tanstack/react-router";

import NewProductForm from "~/components/new-product-form";
import { Button } from "~/components/ui/button";
import { Card, CardContent } from "~/components/ui/card";

export const Route = createFileRoute("/_app/inventory/products/new")({
  component: RouteComponent,
});

function RouteComponent() {
  return (
    <>
      <div className="grid items-center border-b px-4 pb-4">
        <div className="flex items-center gap-2">
          <Button size={"sm"} variant={"outline"} disabled>
            New
          </Button>
          <div className="flex flex-col">
            <Link to="/inventory/products" className="text-primary text-sm hover:underline">
              Products
            </Link>
            <p className="line-clamp-1 min-w-0 text-xs">New</p>
          </div>
        </div>
        <div className="md:col-span-2"></div>
      </div>
      <section className="grid gap-4 p-4 md:grid-cols-3">
        <Card className="col-span-1 md:col-span-2">
          <CardContent>
            <NewProductForm />
          </CardContent>
        </Card>
      </section>
    </>
  );
}
