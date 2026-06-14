import { CreateProductInput } from "@flux/contracts";
import { useForm } from "@tanstack/react-form";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import * as Schema from "effect/Schema";
import { PlusIcon, Trash2Icon } from "lucide-react";

import { Button } from "~/components/ui/button";
import { Field, FieldError, FieldGroup, FieldLabel } from "~/components/ui/field";
import { Input } from "~/components/ui/input";
import {
  Select,
  SelectTrigger,
  SelectContent,
  SelectValue,
  SelectGroup,
  SelectLabel,
  SelectItem,
} from "~/components/ui/select";
import { Spinner } from "~/components/ui/spinner";
import { Textarea } from "~/components/ui/textarea";
import { categoryListQueryOptions } from "~/features/categories";
import { createProductMutationOptions } from "~/features/products";
import { useDebouncedAsyncCallback } from "~/hooks/use-debounce";

import { AsyncSelect } from "./react-select";

export const units = [
  { id: "pcs", name: "Pieces (pcs)" },
  { id: "kg", name: "Kilograms (kg)" },
  { id: "g", name: "Grams (g)" },
  { id: "m", name: "Meters (m)" },
  { id: "cm", name: "Centimeters (cm)" },
  { id: "L", name: "Liters (L)" },
  { id: "ml", name: "Milliliters (ml)" },
  { id: "box", name: "Box" },
  { id: "pack", name: "Pack" },
] as const;

type ProductVariantInput = {
  title: string;
  values: string[];
};

function NewProductForm() {
  const navigate = useNavigate();
  const unitOptions = units.map((unit) => ({ value: unit.id, label: unit.name }));

  const queryClient = useQueryClient();

  const promiseOptions = useDebouncedAsyncCallback(async (inputValue: string) => {
    const response = await queryClient.fetchQuery(
      categoryListQueryOptions({
        page: 1,
        size: 20,
        sort: "name.asc",
        q: inputValue.trim() || "",
      }),
    );

    return response.items.map((category) => ({
      value: category.id,
      label: category.name,
      category,
    }));
  }, 300);

  const mutate = useMutation({
    ...createProductMutationOptions,
    onMutate: async ({ payload: newProduct }) => {
      await queryClient.cancelQueries({ queryKey: ["products"] });
      const previousProducts = queryClient.getQueriesData({ queryKey: ["products"] });
      const tempId = crypto.randomUUID();
      const optimisticProduct = {
        ...newProduct,
        name: "Standard",
        id: tempId,
        isLoading: true,
        sku: "Loading...",
        product: { name: newProduct.name, category: { name: "Loading..." } },
      };
      queryClient.setQueriesData({ queryKey: ["products"] }, (old: unknown) => {
        if (!old || typeof old !== "object") return old;
        const data = old as { items?: unknown[] };
        return { ...old, items: [optimisticProduct, ...(data.items || [])] };
      });
      return { previousProducts, tempId };
    },
    onSuccess: (data, _variables, context) => {
      queryClient.setQueriesData({ queryKey: ["products"] }, (old: unknown) => {
        if (!old || typeof old !== "object") return old;
        const listData = old as { items?: unknown[] };
        return {
          ...old,
          items: listData.items?.map((item: unknown) => {
            const product = item as { id?: string };
            return product.id === context?.tempId ? data : item;
          }),
        };
      });
      queryClient.setQueryData(["products", "getById", data.id], data);
      navigate({ to: "/inventory/products/$id", params: { id: data.id } });
    },
    onError: (_err, _newProduct, context) => {
      queryClient.setQueriesData({ queryKey: ["products"] }, context?.previousProducts);
    },
  });

  const form = useForm({
    defaultValues: {
      name: "",
      unit: "pcs",
      categoryId: "1463528d-ef62-476b-8983-656ae87fa9ee",
      description: "",
      variants: [] as ProductVariantInput[],
    },
    validators: {
      onChange: Schema.toStandardSchemaV1(CreateProductInput),
    },
    onSubmit: async ({ value, formApi }) => {
      await mutate
        .mutateAsync({
          payload: value,
        })
        .then(() => {
          formApi.reset();
        });
    },
  });

  return (
    <form
      id="product-form"
      onSubmit={(e) => {
        e.preventDefault();
        form.handleSubmit();
      }}
    >
      <FieldGroup>
        <form.Field
          name="name"
          children={(field) => {
            const isInvalid = field.state.meta.isTouched && !field.state.meta.isValid;
            return (
              <Field data-invalid={isInvalid}>
                <FieldLabel htmlFor={field.name}>Product Name</FieldLabel>
                <Input
                  id={field.name}
                  placeholder="Enter product name"
                  value={field.state.value}
                  onChange={(e) => field.handleChange(e.target.value)}
                  aria-invalid={isInvalid}
                />
                {isInvalid && <FieldError errors={field.state.meta.errors} />}
              </Field>
            );
          }}
        />
        <div className="grid grid-cols-2 gap-4">
          <form.Field
            name="categoryId"
            children={(field) => {
              const isInvalid = field.state.meta.isTouched && !field.state.meta.isValid;
              return (
                <Field data-invalid={isInvalid}>
                  <FieldLabel htmlFor={field.name}>Category</FieldLabel>

                  <AsyncSelect
                    className="w-full capitalize"
                    cacheOptions
                    defaultOptions
                    loadOptions={promiseOptions}
                    onChange={(e) => field.handleChange(e.value)}
                    defaultValue={field.state.value}
                    aria-invalid={isInvalid}
                  />
                  {isInvalid && <FieldError errors={field.state.meta.errors} />}
                </Field>
              );
            }}
          />
          <form.Field
            name="unit"
            children={(field) => {
              return (
                <Field>
                  <FieldLabel htmlFor={field.name}>Unit of Measure</FieldLabel>
                  <Select
                    value={field.state.value || "pcs"}
                    onValueChange={(value) => field.handleChange(value || "pcs")}
                    items={unitOptions}
                  >
                    <SelectTrigger>
                      <SelectValue placeholder="Select a unit" />
                    </SelectTrigger>
                    <SelectContent alignItemWithTrigger={false}>
                      <SelectGroup>
                        <SelectLabel>UOM</SelectLabel>
                        {unitOptions.map((unit) => (
                          <SelectItem key={unit.value} value={unit.value}>
                            {unit.label}
                          </SelectItem>
                        ))}
                      </SelectGroup>
                    </SelectContent>
                  </Select>
                </Field>
              );
            }}
          />
        </div>
        <form.Field
          name="description"
          children={(field) => {
            const isInvalid = field.state.meta.isTouched && !field.state.meta.isValid;
            return (
              <Field data-invalid={isInvalid}>
                <FieldLabel htmlFor={field.name}>Description</FieldLabel>
                <Textarea
                  id={field.name}
                  placeholder="Enter product description"
                  value={field.state.value}
                  onChange={(e) => field.handleChange(e.target.value)}
                  aria-invalid={isInvalid}
                />
                {isInvalid && <FieldError errors={field.state.meta.errors} />}
              </Field>
            );
          }}
        />
        <form.Field
          name="variants"
          children={(field) => {
            const isInvalid = field.state.meta.isTouched && !field.state.meta.isValid;
            const variants = field.state.value || [];

            const addVariant = () => {
              field.handleChange([...variants, { title: "", values: [] }]);
            };

            const removeVariant = (index: number) => {
              field.handleChange(variants.filter((_, i) => i !== index));
            };

            const updateVariant = (
              index: number,
              nextVariant: { title: string; values: string[] },
            ) => {
              field.handleChange(
                variants.map((variant, i) => (i === index ? nextVariant : variant)),
              );
            };

            return (
              <Field data-invalid={isInvalid}>
                <div className="flex items-center justify-between gap-3">
                  <FieldLabel htmlFor={field.name}>Variants</FieldLabel>
                  <Button type="button" variant="outline" size="sm" onClick={addVariant}>
                    <PlusIcon className="size-4" />
                    Add
                  </Button>
                </div>

                <div className="space-y-3">
                  {variants.map((variant: ProductVariantInput, index: number) => (
                    <div key={`${variant.title}`} className="flex gap-4 rounded-lg border p-3">
                      <div className="flex w-full flex-col items-center gap-2">
                        <Input
                          placeholder="Variant title (e.g. Size, Color)"
                          value={variant.title}
                          onChange={(e) =>
                            updateVariant(index, {
                              ...variant,
                              title: e.target.value,
                            })
                          }
                          aria-invalid={isInvalid}
                        />

                        <Input
                          placeholder="Values separated by commas (e.g. S, M, L)"
                          value={variant.values.join(", ")}
                          onChange={(e) =>
                            updateVariant(index, {
                              ...variant,
                              values: e.target.value
                                .split(",")
                                .map((value) => value.trim())
                                .filter(Boolean),
                            })
                          }
                          aria-invalid={isInvalid}
                        />
                      </div>
                      <div className="flex items-center">
                        <Button
                          type="button"
                          variant="outline"
                          size="icon-sm"
                          onClick={() => removeVariant(index)}
                          aria-label={`Remove variant ${index + 1}`}
                        >
                          <Trash2Icon className="size-4" />
                        </Button>
                      </div>
                    </div>
                  ))}
                </div>

                {isInvalid && <FieldError errors={field.state.meta.errors} />}
              </Field>
            );
          }}
        />
        <Field>
          <form.Subscribe selector={(state) => [state.canSubmit, state.isSubmitting]}>
            {([canSubmit, isSubmitting]) => (
              <Button type="submit" disabled={!canSubmit}>
                {isSubmitting ? <Spinner /> : "Submit"}
              </Button>
            )}
          </form.Subscribe>
        </Field>
      </FieldGroup>
    </form>
  );
}

export default NewProductForm;
