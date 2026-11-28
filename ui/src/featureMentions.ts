import type { FeatureHint } from './pluginHost';

export function findFeatureMentions(text: string, features: readonly FeatureHint[]): FeatureHint[] {
  return features.filter((feature, index) =>
    feature.label.length > 0 && text.includes(feature.label) &&
    features.findIndex(other => other.kind === feature.kind && other.id === feature.id && other.label === feature.label) === index
  ).map(({ kind, id, label }) => ({ kind, id, label }));
}
