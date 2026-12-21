export const PRODUCT_TOUR_EVENT = "helm-product-tour";

export function openProductTour() {
  window.dispatchEvent(new Event(PRODUCT_TOUR_EVENT));
}
