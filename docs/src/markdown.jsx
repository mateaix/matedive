import { memo } from 'react';
import ReactMarkdown from 'react-markdown';
import remarkGfm from 'remark-gfm';

// Keep article-only image dimensions in a single shared module.
export const imageSizes = __IMAGE_SIZES__;
const plugins = [remarkGfm];
export const Markdown = memo(function Markdown(props) {
  return <ReactMarkdown {...props} remarkPlugins={plugins} />;
});
