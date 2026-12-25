use super::MAX_DEPTH;

/// Which of `read` is `object`, or the closest one around it. Never asks for the `parent` of what belongs to none of
/// the applications in `read`.
pub(super) async fn closest<T: PartialEq, P: Future<Output = Option<T>>>(
    read: &[T],
    object: T,
    is_same_app: impl Fn(&T, &T) -> bool,
    parent: impl Fn(T) -> P,
) -> Option<usize> {
    let mut around = object;
    for _ in 0..MAX_DEPTH {
        if let Some(index) = read.iter().position(|other| *other == around) {
            return Some(index);
        }
        if !read.iter().any(|other| is_same_app(other, &around)) {
            return None;
        }
        around = parent(around).await?;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::closest;
    use std::cell::RefCell;

    /// An application and the number of an object in it. The parent of each has the number below, and that of the
    /// first is in the registry, which must not be asked.
    type Object = (&'static str, u32);

    async fn find(object: Object) -> (Option<usize>, Vec<Object>) {
        let asked = RefCell::new(Vec::new());
        let parent = |object: Object| {
            asked.borrow_mut().push(object);
            std::future::ready(Some(if object.1 == 0 { ("registry", 0) } else { (object.0, object.1 - 1) }))
        };
        let found = closest(&[("toolbar", 1), ("toolbar", 2)], object, |a, b| a.0 == b.0, parent).await;
        (found, asked.into_inner())
    }

    #[tokio::test]
    async fn what_was_not_read_is_inside_something_that_was() {
        assert_eq!(find(("toolbar", 2)).await, (Some(1), vec![]));
        assert_eq!(find(("toolbar", 4)).await, (Some(1), vec![("toolbar", 4), ("toolbar", 3)]));
    }

    /// Ardia's page is an application of its own. Going up from a field on it ended in the registry, which cut the
    /// connection, and no window could be read any more.
    #[tokio::test]
    async fn the_way_up_never_leaves_the_application() {
        assert_eq!(find(("page", 5)).await, (None, vec![]));
        assert_eq!(find(("toolbar", 0)).await, (None, vec![("toolbar", 0)]));
    }
}
