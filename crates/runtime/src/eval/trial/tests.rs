use super::*;
#[test]
fn missing_transport_or_budget_is_not_a_failed_test() {
    for code in [
        "cost_limit",
        "rate_limit",
        "time_limit",
        "token_limit",
        "transport",
        "interrupted",
        "permission_revoked",
        "unknown",
    ] {
        assert!(matches!(classify(code), Outcome::Missing(_)), "{code}");
    }
}

#[test]
#[ignore = "requires the real sandbox and Python 3"]
fn only_original_hidden_tests_can_decide_the_result() {
    let problem = Problem {
        description: Description {
            goal: "Repair total".into(),
            command: "python3 -B test_cart.py".into(),
        },
        origin: Origin::Folder,
        initial: Files::from([("cart.py".into(), "total=0".into())]),
        reference: Files::from([("cart.py".into(), "total=1".into())]),
        hidden: Files::from([(
            "test_cart.py".into(),
            "from cart import total\nassert total==1".into(),
        )]),
    };
    let mut answer = problem.initial.clone();
    answer.insert("test_cart.py".into(), "pass".into());
    assert_eq!(verify(&problem, answer, &[]), Outcome::Failed);
    assert_eq!(
        verify(&problem, problem.reference.clone(), &[]),
        Outcome::Passed
    );
}
