## Measurement section

MDen renders this section many times to build the performance fixtures. The paragraph mixes **strong text**, *emphasis*, `inline code`, ~~strikethrough~~ and [a reference link][docs-{n}], so that the reader lays out several styles on each line. A second sentence makes the paragraph wrap at the default window width.

> A block quote with a [direct link](https://example.com) and a footnote reference.[^note-{n}]

- [x] A completed task
- [ ] A pending task with `code`
  - A nested item
  - Another nested item

1. First ordered item
2. Second ordered item

| Language | Typing | Release | Share |
| :------- | :----: | ------: | ----: |
| Rust     | Static | 2015    | 42%   |
| Python   | Dynamic | 1991   | 31%   |
| Go       | Static | 2012    | 27%   |

```rust
fn fibonacci(n: u64) -> u64 {
    match n {
        0 | 1 => n,
        _ => fibonacci(n - 1) + fibonacci(n - 2),
    }
}
```

```python
def greet(name: str) -> str:
    return f"Hello, {name}!"
```

![MDen logo](mden.png)

---

[docs-{n}]: https://example.com/docs
[^note-{n}]: A footnote in each section.

